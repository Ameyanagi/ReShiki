use super::*;
use crate::app::xtb;
use crate::app::xtb::level::Level;
use reshiki::document::{Arrow, Point};
use reshiki::models3d::{self, Hydrogen, Model3d, Placed};
use reshiki::qcdata::XtbMethod;
use reshiki::reactions::{Participant, Reaction};

fn drawing() -> (Document, Vec<u64>) {
    let mut doc = Document::default();
    let atoms: Vec<_> = [0., 240., 480.]
        .into_iter()
        .map(|x| doc.add_atom("C", Point::new(x, 0.)))
        .collect();
    let mut arrows = Vec::new();
    for index in 0..2 {
        let arrow = doc.next_id();
        doc.arrows.push(Arrow::new(
            arrow,
            Point::new(80. + index as f32 * 240., 0.),
            Point::new(160. + index as f32 * 240., 0.),
            Default::default(),
            Default::default(),
        ));
        let mut reaction = Reaction::new(arrow);
        reaction.reactants = vec![Participant {
            atoms: vec![atoms[index]],
            coefficient: 1,
        }];
        reaction.products = vec![Participant {
            atoms: vec![atoms[index + 1]],
            coefficient: 1,
        }];
        doc.reactions.push(reaction);
        arrows.push(arrow);
    }
    (doc, arrows)
}

fn plan() -> Plan {
    let (doc, arrows) = drawing();
    Plan::read(&doc, &arrows).unwrap()
}

fn input() -> TsInput {
    TsInput {
        document: Document::default(),
        plan: TsPlan {
            start: Side::Reactant,
            start_atoms: vec![1],
            mapped: vec![],
            mapped_hydrogens: vec![],
            dihydrogen: None,
            form: vec![],
            break_: vec![],
            hydrogen_moves: vec![],
            shape: (1, 1),
            drawn_charges: (0, 0),
            atoms: 1,
        },
        images: 10,
        charge: 0,
        multiplicity: 1,
        automatic: false,
    }
}

fn request() -> Request {
    let plan = plan();
    Request {
        drawings: Default::default(),
        options: vec![StepOptions::default(); plan.steps.len()],
        inputs: vec![Ok(Some(input())); plan.steps.len()],
        plan,
        level: Level::gas(XtbMethod::Gfn2Xtb),
        threads: 1,
        retry: None,
        cache: Vec::new(),
        serial: 1,
        mlip: None,
    }
}

fn distinct_request() -> Request {
    let mut request = request();
    let representative = request.plan.species[0].clone();
    request.plan.species = (0..3)
        .map(|index| {
            let mut species = representative.clone();
            species.key = format!("fake species {index}");
            species
        })
        .collect();
    for (index, step) in request.plan.steps.iter_mut().enumerate() {
        step.reactants = vec![super::super::super::plan::Term {
            species: index,
            coefficient: 1,
        }];
        step.products = vec![super::super::super::plan::Term {
            species: index + 1,
            coefficient: 1,
        }];
    }
    request
}

fn species_value(index: usize, level: Level) -> SpeciesValue {
    let frame = Arc::new(Frame {
        numbers: vec![6],
        positions_angstrom: vec![[0.; 3]],
        isotopes: Vec::new(),
        masses_amu: Vec::new(),
        charge: 0,
        multiplicity: 1,
        drawing_atoms: Vec::new(),
    });
    let mut computed = xtb::run::example_computed(-1., 1.);
    computed.method = driver::worker_method(level.method);
    if level.method == XtbMethod::Mlip {
        computed.settings.mlip = Some(qcdata::MlipSettings {
            model_id: "orbmol-v2-fp16".into(),
            model_name: "OrbMol-v2".into(),
            weights_sha256: Some("aaaa".into()),
            backend: Some("metal-fp32".into()),
            electronic_properties: None,
        });
    }
    let mut result = computed
        .to_calc_result(
            &frame,
            qcdata::Task::Optimize,
            &xtb::run::example_engine(),
            None,
        )
        .unwrap();
    result.status = qcdata::Status::Converged;
    SpeciesValue {
        species: index,
        level,
        frame,
        result: Arc::new(result),
        launch: None,
    }
}

fn thermo_value(index: usize, energy: f64, correction: f64) -> SpeciesValue {
    let frame = Arc::new(Frame {
        numbers: vec![8, 1, 1],
        positions_angstrom: xtb::tests::START.to_vec(),
        isotopes: Vec::new(),
        masses_amu: Vec::new(),
        charge: 0,
        multiplicity: 1,
        drawing_atoms: Vec::new(),
    });
    let report = xtb::tests::optfreq(&frame.positions_angstrom, &frame.positions_angstrom);
    let mut result = report
        .computed
        .to_calc_result(
            &frame,
            qcdata::Task::Optimize,
            &xtb::run::example_engine(),
            None,
        )
        .unwrap();
    result.energy_hartree = Some(energy);
    result.status = qcdata::Status::Converged;
    let thermo = result.thermo.as_mut().unwrap();
    thermo.gibbs_correction_hartree = correction;
    thermo.enthalpy_correction_hartree =
        correction + thermo.temperature_k * thermo.entropy_hartree_per_k;
    assert!(transition_thermo(&result, &frame));
    SpeciesValue {
        species: index,
        level: Level::gas(XtbMethod::Gfn2Xtb),
        frame,
        result: Arc::new(result),
        launch: None,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Job {
    Species(usize),
    Transition(u64),
}

#[derive(Clone, Copy)]
enum MockOptimization {
    Unchanged,
    InvertedCentre,
    IncompleteFrame,
}

#[derive(Default)]
struct Fake {
    species: Vec<(usize, bool)>,
    transitions: Vec<u64>,
    fail_ts: BTreeSet<u64>,
    frequency_warning: bool,
    cancel_after_species: bool,
    cancel_species: Option<usize>,
    cancel_hessian: Option<usize>,
    optimized_starts: usize,
    encounter_starts: Vec<Result<Vec<Vec<Option<u64>>>, String>>,
    instance: Option<ReactantFrame>,
    order: Vec<Job>,
    thermo: bool,
    mock_optimization: Option<(usize, MockOptimization)>,
    discovered: Option<DiscoveredPath>,
    cancel_after_ts: bool,
    energies: Vec<f64>,
    ts_energy: Option<f64>,
}

impl Backend for Fake {
    fn species(
        &mut self,
        job: SpeciesJob<'_>,
        cancel: &Cancel,
        minimum: &mut dyn FnMut(&SpeciesValue),
    ) -> Result<SpeciesComputed, SpeciesFailure> {
        self.species.push((job.index, job.frequencies));
        self.order.push(Job::Species(job.index));
        if let Some((index, mock)) = self.mock_optimization
            && job.index == index
        {
            let native = Native {
                executable: PathBuf::from("/this/path/must/not/be/executed"),
                threads: 1,
                mlip: None,
            };
            return native.compute_species(job, cancel, minimum, |input| {
                let mut frame = input.clone();
                if matches!(mock, MockOptimization::InvertedCentre) {
                    for xyz in &mut frame.positions_angstrom {
                        xyz[0] = -xyz[0];
                    }
                }
                let result = xtb::run::example_computed(-1., 1.)
                    .to_calc_result(
                        &frame,
                        qcdata::Task::Optimize,
                        &xtb::run::example_engine(),
                        None,
                    )
                    .unwrap();
                if matches!(mock, MockOptimization::IncompleteFrame) {
                    frame.positions_angstrom.pop();
                }
                Ok((Arc::new(frame), Arc::new(result)))
            });
        }
        let SpeciesJob {
            index,
            level,
            frequencies,
            cached,
            ..
        } = job;
        if frequencies && self.cancel_hessian == Some(index) {
            minimum(&cached.unwrap_or_else(|| species_value(index, level)));
            cancel.cancel();
            return Err(SpeciesFailure::Calculation(
                "Scheme calculation canceled".into(),
            ));
        }
        if self.cancel_after_species || self.cancel_species == Some(index) {
            cancel.cancel();
            return Err(SpeciesFailure::Calculation(
                "Scheme calculation canceled".into(),
            ));
        }
        Ok(SpeciesComputed {
            value: cached.unwrap_or_else(|| {
                let energy = self.energies.get(index).copied().unwrap_or(-1.);
                if self.thermo && frequencies {
                    thermo_value(index, energy, 0.01 * (index + 1) as f64)
                } else {
                    let mut value = species_value(index, level);
                    Arc::make_mut(&mut value.result).energy_hartree = Some(energy);
                    value
                }
            }),
            warning: (self.frequency_warning && frequencies).then(|| "Fake Hessian failure".into()),
        })
    }
    fn transition(
        &mut self,
        job: TransitionJob<'_>,
        cancel: &Cancel,
        progress: &mut dyn FnMut(job::Progress),
    ) -> Result<TransitionComputed, String> {
        let TransitionJob {
            input,
            start,
            arrow,
            level,
            free,
            ..
        } = job;
        self.transitions.push(arrow);
        self.order.push(Job::Transition(arrow));
        let encounter_start_launch = match start {
            TransitionStart::Single(optimized) => {
                self.optimized_starts += usize::from(optimized.is_some());
                None
            }
            TransitionStart::Encounter(reactants) => {
                let reactants = reactants.map(|items| {
                    items
                        .into_iter()
                        .map(|item| match item {
                            Reactant::Optimized(frame) => frame,
                            Reactant::Instance {
                                atoms,
                                charge,
                                multiplicity,
                            } => {
                                let (frame, order) =
                                    self.instance.take().expect("unexpected instance");
                                assert!(reshiki::calculation_result::same_drawn_atoms(
                                    &order, &atoms
                                ));
                                assert_eq!(
                                    (charge, multiplicity),
                                    (frame.charge, frame.multiplicity)
                                );
                                (frame, order)
                            }
                        })
                        .collect::<Vec<_>>()
                });
                match &reactants {
                    Ok(frames) => self
                        .encounter_starts
                        .push(Ok(frames.iter().map(|(_, atoms)| atoms.clone()).collect())),
                    Err(reason) => self.encounter_starts.push(Err(reason.clone())),
                }
                let reactants = reactants?;
                let unpaired = input
                    .multiplicity
                    .checked_sub(1)
                    .ok_or("Multiplicity must be positive")?;
                let (built, _) = encounter_start(
                    &input.document,
                    &input.plan,
                    level.effective(),
                    free,
                    (input.charge, unpaired),
                    || Ok(reactants),
                )?;
                Some(built.launch)
            }
        };
        progress(job::Progress::Stage(Stage::Saddle));
        if self.fail_ts.contains(&arrow) {
            return Err("Fake TS worker failure".into());
        }
        let saddle_energy = self.ts_energy.unwrap_or(-0.9);
        if let Some(launch) = encounter_start_launch {
            let frame = Arc::clone(&launch.frame);
            let mut computed = xtb::run::example_computed(saddle_energy, 1.);
            computed.method = driver::worker_method(level.method);
            computed.settings.charge = frame.charge;
            computed.settings.uhf = frame.multiplicity.saturating_sub(1);
            let mut result = computed
                .to_calc_result(
                    &frame,
                    qcdata::Task::Energy,
                    &xtb::run::example_engine(),
                    None,
                )
                .unwrap();
            result.task = qcdata::Task::TransitionState;
            result.status = qcdata::Status::Converged;
            result.energy_hartree = Some(saddle_energy);
            result.input_frame = Some(frame.hash());
            result.endpoints = Some(qcdata::Endpoints {
                reactant: frame.hash(),
                product: frame.hash(),
            });
            result.trajectory = Some(qcdata::Trajectory {
                numbers: frame.numbers.clone(),
                isotopes: frame.isotopes.clone(),
                masses_amu: frame.masses_amu.clone(),
                charge: frame.charge,
                multiplicity: frame.multiplicity,
                positions_angstrom: Vec::new(),
                energies_hartree: vec![saddle_energy - 0.1, saddle_energy, saddle_energy - 0.12],
                labels: Vec::new(),
                minimizer_energies_hartree: Vec::new(),
                cluster_sizes: Vec::new(),
                rmsd_to_best_angstrom: Vec::new(),
            });
            let reaction = reshiki::reaction_mapping::reaction(&input.document, arrow).unwrap();
            let context = arrow_data::context(
                &input.document,
                reaction,
                &input.plan,
                "Reaction scheme step".into(),
                Some("Reactant"),
            );
            let mut mapping = arrow_data::mapping(&input.document, &input.plan);
            mapping.automatic = input.automatic;
            result.run = Some(qcdata::RunSummary {
                seconds: 1.,
                scf_iterations: Vec::new(),
                finished: None,
                search: None,
                transition_state: Some(Box::new(qcdata::TransitionStateRun {
                    method: level.method,
                    refined_from: None,
                    irc: None,
                    arrow: Some(arrow),
                    context: Some(context),
                    free_energy: free,
                    endpoint_energies_hartree: Some([saddle_energy - 0.1, saddle_energy - 0.12]),
                    independent_endpoints: None,
                    separated_reactants_hartree: None,
                    endpoint_thermo: None,
                    reached_positions_angstrom: Vec::new(),
                    saddle_converged: true,
                    imaginary: 1,
                    imaginary_cm1: Some(-420.),
                    climbing_image: 1,
                    forming_bonds: Vec::new(),
                    breaking_bonds: Vec::new(),
                    mapping,
                    diagnostics: Vec::new(),
                })),
            });
            result.validate(&frame).unwrap();
            if self.cancel_after_ts {
                cancel.cancel();
            }
            return Ok(TransitionComputed {
                result: Arc::new(result),
                frames: vec![frame],
                discovered: self.discovered.take(),
                launch,
            });
        }
        let value = if self.thermo && free {
            thermo_value(0, saddle_energy, 0.05)
        } else {
            species_value(0, level)
        };
        let mut result = (*value.result).clone();
        result.task = qcdata::Task::TransitionState;
        result.energy_hartree = Some(saddle_energy);
        if self.cancel_after_ts {
            cancel.cancel();
        }
        Ok(TransitionComputed {
            result: Arc::new(result),
            frames: vec![Arc::clone(&value.frame)],
            discovered: self.discovered.take(),
            launch: Launch {
                frame: value.frame,
                atoms: vec![Some(1)],
                baseline: "fake".into(),
            },
        })
    }
}

fn step_values(events: &[EventKind]) -> Vec<(usize, &StepValue)> {
    events
        .iter()
        .filter_map(|event| match event {
            EventKind::Step { index, value } => Some((*index, value)),
            _ => None,
        })
        .collect()
}

#[test]
fn d2_defaults_are_electronic_reaction_energy_and_barrier_only() {
    let options = StepOptions::default();
    assert!(options.reaction_energy && options.barrier);
    assert!(!options.free_energy && !options.free_barrier && !options.frequencies());
}

#[test]
fn all_distinct_minima_finish_before_the_first_ts_job() {
    let mut request = request();
    request.plan = plan::example().1;
    let mut fake = Fake::default();
    calculate(&request, &mut fake, &Cancel::default(), |_| {}).unwrap();
    let species = request.plan.species.len();
    assert!(species > 2);
    assert_eq!(fake.species.len(), species);
    assert!(
        fake.order[..species]
            .iter()
            .all(|job| matches!(job, Job::Species(_)))
    );
    assert!(
        fake.order[species..]
            .iter()
            .all(|job| matches!(job, Job::Transition(_)))
    );
}

#[test]
fn endpoint_only_steps_complete_before_an_earlier_arrow_starts_its_ts() {
    let mut request = request();
    request.plan = plan::example().1;
    request.options[1].barrier = false;
    let mut fake = Fake::default();
    let mut events = Vec::new();
    calculate(&request, &mut fake, &Cancel::default(), |event| {
        events.push(event)
    })
    .unwrap();
    let finished_endpoint = events
        .iter()
        .position(|event| matches!(event, EventKind::Step { index: 1, .. }))
        .unwrap();
    let first_ts = events
        .iter()
        .position(|event| matches!(event, EventKind::Progress(Progress { stage: Some(_), .. })))
        .unwrap();
    assert!(finished_endpoint < first_ts);
    assert_eq!(
        step_values(&events)
            .iter()
            .map(|(index, _)| *index)
            .collect::<Vec<_>>(),
        [1, 0]
    );
}

#[test]
fn a_free_barrier_only_requests_frequencies_for_its_separate_reactants() {
    let mut request = request();
    request.plan = plan::example().1;
    request.options = vec![
        StepOptions {
            reaction_energy: false,
            barrier: false,
            free_energy: false,
            free_barrier: false
        };
        2
    ];
    request.options[1].barrier = true;
    request.options[1].free_barrier = true;
    let step = &request.plan.steps[1];
    assert!(
        step.reactants.len() > 1,
        "fixture is an association with separate reactants"
    );
    let expected_reactants: BTreeSet<_> = step.reactants.iter().map(|term| term.species).collect();
    let mut fake = Fake {
        thermo: true,
        ..Default::default()
    };
    let mut events = Vec::new();
    calculate(&request, &mut fake, &Cancel::default(), |event| {
        events.push(event)
    })
    .unwrap();
    let frequencies: BTreeSet<_> = fake
        .species
        .iter()
        .filter_map(|&(index, frequency)| frequency.then_some(index))
        .collect();
    assert_eq!(frequencies, expected_reactants);
    let value = step_values(&events)[0].1;
    let electronic: f64 = step
        .reactants
        .iter()
        .map(|term| -f64::from(term.coefficient))
        .sum();
    let reactant_g: f64 = step
        .reactants
        .iter()
        .map(|term| f64::from(term.coefficient) * (-1. + 0.01 * (term.species + 1) as f64))
        .sum();
    assert!((value.barrier.unwrap() - (-0.9 - electronic) * qcdata::KCAL_PER_HARTREE).abs() < 1e-8);
    assert!(
        (value.free_barrier.unwrap() - (-0.9 + 0.05 - reactant_g) * qcdata::KCAL_PER_HARTREE).abs()
            < 1e-8
    );
    assert!(value.error.is_none());
    assert!(value.gibbs.is_none());
}

#[test]
fn one_shared_species_job_serves_both_steps_and_coefficients_weight_the_sum() {
    let mut request = request();
    assert_eq!(
        request.plan.species.len(),
        1,
        "identical methane drawings share one calculation"
    );
    request.plan.steps[0].products[0].coefficient = 2;
    let mut fake = Fake::default();
    let mut events = Vec::new();
    calculate(&request, &mut fake, &Cancel::default(), |event| {
        events.push(event)
    })
    .unwrap();
    assert_eq!(fake.species.len(), 1);
    assert_eq!(fake.transitions, request.plan.arrows);
    let values = step_values(&events);
    assert_eq!(values.len(), 2);
    assert!((values[0].1.energy.unwrap() + qcdata::KCAL_PER_HARTREE).abs() < 1e-8);
    assert_eq!(values[1].1.energy, Some(0.));
    assert!(
        values
            .iter()
            .all(|(_, value)| value.barrier.is_some() && value.error.is_none())
    );
}

#[test]
fn failed_ts_keeps_its_endpoint_energy_and_the_next_step_runs() {
    let request = request();
    let mut fake = Fake::default();
    fake.fail_ts.insert(request.plan.steps[0].arrow);
    let mut events = Vec::new();
    calculate(&request, &mut fake, &Cancel::default(), |event| {
        events.push(event)
    })
    .unwrap();
    let values = step_values(&events);
    assert_eq!(values[0].1.energy, Some(0.));
    assert!(values[0].1.transition_state_requested);
    assert!(values[0].1.ts.is_none());
    assert!(values[0].1.barrier.is_none());
    assert!(
        values[0]
            .1
            .error
            .as_ref()
            .unwrap()
            .contains("Fake TS worker failure")
    );
    assert!(values[1].1.barrier.is_some());
    assert_eq!(fake.transitions.len(), 2);
}

fn add_chiral_molecule(doc: &mut Document, x: f32) -> Vec<u64> {
    let carbon = doc.add_atom("C", Point::new(x, 0.));
    let fluorine = doc.add_atom("F", Point::new(x, -28.));
    let chlorine = doc.add_atom("Cl", Point::new(x - 28., 14.));
    let bromine = doc.add_atom("Br", Point::new(x + 28., 14.));
    doc.add_bond(carbon, fluorine, 1, "wedge");
    doc.add_bond(carbon, chlorine, 1, "plain");
    doc.add_bond(carbon, bromine, 1, "plain");
    let atoms = [carbon, fluorine, chlorine, bromine]
        .into_iter()
        .zip([[0., 0., 0.], [0., 1., 0.8], [-1., -0.5, 0.], [1., -0.5, 0.]])
        .map(|(id, xyz)| Placed { id, xyz })
        .collect();
    let hydrogens = vec![Hydrogen {
        parent: carbon,
        xyz: [0., 0., -1.],
    }];
    doc.models.push(Model3d::new(
        doc,
        atoms,
        hydrogens,
        models3d::ForceField::Mmff94s,
    ));
    vec![carbon, fluorine, chlorine, bromine]
}

fn chiral_drawing() -> Document {
    let mut doc = Document::default();
    add_chiral_molecule(&mut doc, 0.);
    models3d::require_version(&mut doc);
    doc
}

fn chiral_scheme() -> (Document, Plan) {
    let mut doc = Document::default();
    let molecules: Vec<_> = [0., 240., 480.]
        .into_iter()
        .map(|x| add_chiral_molecule(&mut doc, x))
        .collect();
    let mut arrows = Vec::new();
    for index in 0..2 {
        let arrow = doc.next_id();
        doc.arrows.push(Arrow::new(
            arrow,
            Point::new(80. + index as f32 * 240., 0.),
            Point::new(160. + index as f32 * 240., 0.),
            Default::default(),
            Default::default(),
        ));
        let mut reaction = Reaction::new(arrow);
        reaction.reactants = vec![Participant {
            atoms: molecules[index].clone(),
            coefficient: 1,
        }];
        reaction.products = vec![Participant {
            atoms: molecules[index + 1].clone(),
            coefficient: 1,
        }];
        doc.reactions.push(reaction);
        arrows.push(arrow);
    }
    models3d::require_version(&mut doc);
    let plan = Plan::read(&doc, &arrows).unwrap();
    assert_eq!(plan.species.len(), 1);
    (doc, plan)
}

fn store_chiral_seed(doc: &mut Document, atoms: &[u64], inverted: bool) {
    let launch = science::launch(doc, atoms[0], 0, 1).unwrap();
    let mut frame = (*launch.frame).clone();
    if inverted {
        for xyz in &mut frame.positions_angstrom {
            xyz[0] = -xyz[0];
        }
    }
    let mut result = xtb::run::example_computed(-2., 1.)
        .to_calc_result(
            &frame,
            qcdata::Task::Optimize,
            &xtb::run::example_engine(),
            None,
        )
        .unwrap();
    result.input_frame = Some(launch.frame.hash());
    result.status = qcdata::Status::Converged;
    if let qcdata::Settings::Xtb(settings) = &mut result.settings {
        settings.convergence = Some(qcdata::Convergence::Tight);
    }
    science::attach(doc, &launch, vec![frame], result).unwrap();
    assert!(
        transition::energy::scheme_reusable(
            doc,
            atoms,
            0,
            1,
            Level::gas(XtbMethod::Gfn2Xtb),
            false
        )
        .is_some(),
        "the fixture must pass the ordinary cache eligibility rules"
    );
}

#[test]
fn seeded_stereo_uses_the_original_drawn_copy_before_reusing_its_energy() {
    for inverted in [false, true] {
        let (mut doc, plan) = chiral_scheme();
        let second = &plan.species[0].instances[1];
        store_chiral_seed(&mut doc, second, inverted);
        let mut state = State::default();
        state.seed(
            &doc,
            &plan,
            Level::gas(XtbMethod::Gfn2Xtb),
            None,
            &[StepOptions::default(); 2],
        );
        assert_eq!(state.cache.len(), usize::from(!inverted));
        let mut request = request();
        request.plan = plan;
        request.cache = state.request_cache(&request.plan, request.level, None, false);
        let mut fake = Fake {
            mock_optimization: Some((0, MockOptimization::Unchanged)),
            ..Default::default()
        };
        let mut events = Vec::new();
        calculate(&request, &mut fake, &Cancel::default(), |event| {
            events.push(event)
        })
        .unwrap();
        assert_eq!(fake.species.len(), usize::from(inverted));
        let value = events
            .iter()
            .find_map(|event| match event {
                EventKind::Species { value, .. } => Some(value),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            value.result.energy_hartree,
            Some(if inverted { -1. } else { -2. })
        );
        assert!(step_values(&events).iter().all(|(_, value)| {
            value.energy == Some(0.) && value.barrier.is_some() && value.error.is_none()
        }));
    }
}

#[test]
fn rejected_seed_cannot_supply_energy_when_the_fresh_optimization_also_changes_stereo() {
    let (mut doc, plan) = chiral_scheme();
    store_chiral_seed(&mut doc, &plan.species[0].instances[1], true);
    let mut state = State::default();
    state.seed(
        &doc,
        &plan,
        Level::gas(XtbMethod::Gfn2Xtb),
        None,
        &[StepOptions::default(); 2],
    );
    assert!(state.cache.is_empty());
    let mut request = request();
    request.plan = plan;
    request.cache = state.request_cache(&request.plan, request.level, None, false);
    let mut fake = Fake {
        mock_optimization: Some((0, MockOptimization::InvertedCentre)),
        ..Default::default()
    };
    let mut events = Vec::new();
    calculate(&request, &mut fake, &Cancel::default(), |event| {
        events.push(event)
    })
    .unwrap();
    assert_eq!(fake.species, [(0, false)]);
    assert!(fake.transitions.is_empty());
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, EventKind::Species { .. }))
    );
    let values = step_values(&events);
    assert_eq!(values.len(), 2);
    for (_, value) in values {
        assert!(value.energy.is_none() && value.gibbs.is_none() && value.barrier.is_none());
        assert!(
            value
                .error
                .as_ref()
                .unwrap()
                .ends_with("Optimization changed the configuration at C1 (inverted).")
        );
    }
}

#[test]
fn rejected_species_stereo_fails_all_dependent_steps_and_keeps_the_queue_running() {
    let mut request = distinct_request();
    request.plan.species[1].calculation = chiral_drawing();
    request.plan.species[1].label = "2".into();
    request.options[0].free_energy = true;
    let mut independent = request.plan.steps[1].clone();
    independent.arrow += 1;
    independent.reactants[0].species = 0;
    let independent_arrow = independent.arrow;
    request.plan.steps.push(independent);
    request.options.push(StepOptions::default());
    request.inputs.push(Ok(Some(input())));

    for (mock, expected) in [
        (
            MockOptimization::InvertedCentre,
            "2: Optimization changed the configuration at C1 (inverted).",
        ),
        (
            MockOptimization::IncompleteFrame,
            "2: The stereo check could not run:",
        ),
    ] {
        let mut fake = Fake {
            mock_optimization: Some((1, mock)),
            thermo: true,
            ..Default::default()
        };
        let mut state = State::default();
        state.serial = request.serial;
        state.running = true;
        state.steps = vec![StepStatus::Pending; 3];
        state.report.steps = vec![None; 3];
        calculate(&request, &mut fake, &Cancel::default(), |kind| {
            assert!(state.accept(Event {
                serial: request.serial,
                kind,
            }));
        })
        .unwrap();
        assert_eq!(fake.species, [(0, true), (1, true), (2, false)]);
        assert_eq!(fake.transitions, [independent_arrow]);
        assert_eq!(state.cache.len(), 2);
        assert!(state.report.species(1).is_none());
        assert!(
            state
                .cache
                .iter()
                .all(|v| v.key != request.plan.species[1].key)
        );
        for index in 0..2 {
            assert!(
                matches!(&state.steps[index], StepStatus::Failed(reason) if reason.starts_with(expected))
            );
            let value = state.step(index).unwrap();
            assert!(value.energy.is_none() && value.gibbs.is_none() && value.barrier.is_none());
        }
        assert_eq!(state.steps[2], StepStatus::Done);
        assert_eq!(state.step(2).unwrap().energy, Some(0.));
        assert!(state.step(2).unwrap().barrier.is_some());
    }
}

#[test]
fn frequency_failure_only_affects_steps_that_request_free_energy() {
    let mut request = request();
    request.options[0].barrier = false;
    request.options[1].barrier = false;
    request.options[1].free_energy = true;
    let mut fake = Fake {
        frequency_warning: true,
        ..Default::default()
    };
    let mut events = Vec::new();
    calculate(&request, &mut fake, &Cancel::default(), |event| {
        events.push(event)
    })
    .unwrap();
    assert_eq!(
        fake.species,
        [(0, true)],
        "one frequency request upgrades the shared species once"
    );
    let values = step_values(&events);
    assert_eq!(values[0].1.energy, Some(0.));
    assert!(values[0].1.error.is_none());
    assert!(!values[0].1.transition_state_requested);
    assert_eq!(values[1].1.energy, Some(0.));
    assert!(values[1].1.gibbs.is_none());
    assert!(!values[1].1.transition_state_requested);
    assert!(
        values[1]
            .1
            .error
            .as_ref()
            .unwrap()
            .contains("Fake Hessian failure")
    );
}

#[test]
fn retry_only_runs_the_requested_ts_and_reuses_shared_species() {
    let mut request = request();
    let value = species_value(0, request.level);
    request.cache.push(Cached {
        key: request.plan.species[0].key.clone(),
        level: request.level,
        mlip: None,
        frame: value.frame,
        result: value.result,
        launch: value.launch,
    });
    request.retry = Some(1);
    let mut fake = Fake::default();
    let mut events = Vec::new();
    calculate(&request, &mut fake, &Cancel::default(), |event| {
        events.push(event)
    })
    .unwrap();
    assert!(fake.species.is_empty());
    assert_eq!(fake.transitions, [request.plan.steps[1].arrow]);
    assert_eq!(
        step_values(&events)
            .iter()
            .map(|(index, _)| *index)
            .collect::<Vec<_>>(),
        [1]
    );
}

#[test]
fn retry_keeps_the_exact_minima_used_by_retained_rows() {
    let mut request = distinct_request();
    let originals: Vec<_> = (0..3)
        .map(|index| {
            let mut value = species_value(index, request.level);
            Arc::make_mut(&mut value.result).energy_hartree = Some(-1. - index as f64);
            value
        })
        .collect();
    let original = &originals[1];
    let mut newer = (*original).clone();
    Arc::make_mut(&mut newer.result).energy_hartree = Some(-2.01);
    let mut state = State::default();
    state.report.species = originals.clone();
    let mut retained = StepValue::empty(request.plan.steps[0].arrow, request.level);
    retained.energy = Some(-qcdata::KCAL_PER_HARTREE);
    state.report.steps = vec![Some(retained), None];
    state.cache_value(
        request.plan.species[1].key.clone(),
        request.level,
        newer.frame,
        newer.result,
        None,
    );
    request.retry = Some(1);
    request.cache = state.request_cache(&request.plan, request.level, None, true);
    assert!(
        request
            .cache
            .iter()
            .any(|value| Arc::ptr_eq(&value.result, &original.result))
    );
    let mut fake = Fake::default();
    let mut events = Vec::new();
    calculate(&request, &mut fake, &Cancel::default(), |event| {
        events.push(event)
    })
    .unwrap();
    assert!(fake.species.is_empty());
    let reused = events
        .iter()
        .find_map(|event| match event {
            EventKind::Species { value, .. } if value.species == 1 => Some(value),
            _ => None,
        })
        .unwrap();
    assert!(Arc::ptr_eq(&reused.result, &original.result));
    let overall =
        state.step(0).unwrap().energy.unwrap() + step_values(&events)[0].1.energy.unwrap();
    assert!((overall + 2. * qcdata::KCAL_PER_HARTREE).abs() < 1e-8);
}

#[test]
fn cache_seeding_finds_an_eligible_result_on_a_later_drawn_copy() {
    let (mut doc, arrows) = drawing();
    // Isolated oxygen drawings are water, for which the existing minimum
    // fixture supplies a valid atom order and ordinary-cache eligibility.
    for atom in &mut doc.atoms {
        atom.element = "O".into();
    }
    let plan = Plan::read(&doc, &arrows).unwrap();
    assert_eq!(plan.species.len(), 1);
    let species = &plan.species[0];
    let second = species.instances[1][0];
    let value = thermo_value(0, -1., 0.01);
    let mut result = (*value.result).clone();
    if let qcdata::Settings::Xtb(settings) = &mut result.settings {
        settings.convergence = Some(qcdata::Convergence::Tight);
    }
    let launch = Launch {
        frame: value.frame,
        atoms: vec![Some(second), None, None],
        baseline: science::baseline(&doc, &[second]),
    };
    science::attach(&mut doc, &launch, vec![(*launch.frame).clone()], result).unwrap();
    let mut state = State::default();
    state.seed(
        &doc,
        &plan,
        Level::gas(XtbMethod::Gfn2Xtb),
        None,
        &[StepOptions::default(); 2],
    );
    assert_eq!(state.cache.len(), 1);
    assert_eq!(state.cache[0].launch.as_ref().unwrap().atoms, launch.atoms);
    let mut request = request();
    request.plan = plan;
    request.cache = std::mem::take(&mut state.cache);
    let mut fake = Fake::default();
    calculate(&request, &mut fake, &Cancel::default(), |_| {}).unwrap();
    assert!(
        fake.species.is_empty(),
        "the eligible duplicate must be reused"
    );
}

#[test]
fn endpoint_results_survive_cancel_during_an_unrelated_minimum_with_or_without_a_barrier() {
    for barrier in [false, true] {
        let mut request = distinct_request();
        for options in &mut request.options {
            options.barrier = barrier;
        }
        let mut fake = Fake {
            cancel_species: Some(2),
            ..Default::default()
        };
        let mut events = Vec::new();
        assert!(
            calculate(&request, &mut fake, &Cancel::default(), |event| events
                .push(event))
            .is_err()
        );
        let published: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                EventKind::Step { index, .. } | EventKind::Endpoints { index, .. } => Some(*index),
                _ => None,
            })
            .collect();
        assert_eq!(published, [0]);
        let mut state = State::default();
        state.serial = request.serial;
        state.running = true;
        state.steps = vec![StepStatus::Pending; 2];
        state.report.steps = vec![None; 2];
        for kind in events {
            assert!(state.accept(Event {
                serial: request.serial,
                kind
            }));
        }
        state.cancel();
        assert_eq!(
            state.steps[0],
            if barrier {
                StepStatus::Cancelled
            } else {
                StepStatus::Done
            }
        );
        assert_eq!(state.steps[1], StepStatus::Cancelled);
        assert_eq!(state.step(0).unwrap().energy, Some(0.));
        assert!(state.step(0).unwrap().barrier.is_none());
    }
}

#[test]
fn electronic_row_is_published_before_the_shared_products_hessian() {
    for free_energy in [false, true] {
        let mut request = distinct_request();
        request.options[0].barrier = false;
        request.options[0].free_energy = free_energy;
        request.options[1].reaction_energy = false;
        request.options[1].barrier = false;
        request.options[1].free_energy = true;
        let mut fake = Fake {
            cancel_hessian: Some(1),
            thermo: true,
            ..Default::default()
        };
        let cancel = Cancel::default();
        let mut state = State::default();
        state.serial = request.serial;
        state.running = true;
        state.steps = vec![StepStatus::Pending; 2];
        state.report.steps = vec![None; 2];
        assert!(
            calculate(&request, &mut fake, &cancel, |kind| {
                assert!(
                    !cancel.is_cancelled(),
                    "publish before starting the Hessian"
                );
                assert!(state.accept(Event {
                    serial: request.serial,
                    kind,
                }));
            })
            .is_err()
        );
        state.cancel();
        assert_eq!(fake.species, [(0, free_energy), (1, true)]);
        assert_eq!(state.report.species.len(), 2);
        assert_eq!(state.step(0).unwrap().energy, Some(0.));
        assert!(state.step(0).unwrap().gibbs.is_none());
        assert_eq!(
            state.steps[0],
            if free_energy {
                StepStatus::Cancelled
            } else {
                StepStatus::Done
            }
        );
        assert_eq!(state.steps[1], StepStatus::Cancelled);
        assert!(state.step(1).is_none());
    }
}

#[test]
fn a_balancing_species_is_visited_before_a_later_steps_unrelated_minimum() {
    let mut request = distinct_request();
    // Species 2 represents a detached balancing product discovered after all
    // drawn species; it still belongs to the first row's dependency set.
    request.plan.steps[0].products[0].species = 2;
    request.plan.steps[1].reactants[0].species = 2;
    request.plan.steps[1].products[0].species = 1;
    let mut fake = Fake::default();
    calculate(&request, &mut fake, &Cancel::default(), |_| {}).unwrap();
    assert_eq!(
        fake.species
            .iter()
            .map(|(index, _)| *index)
            .collect::<Vec<_>>(),
        [0, 2, 1]
    );
}

#[test]
fn cache_entries_never_cross_electronic_methods() {
    let mut request = request();
    let value = species_value(0, request.level);
    request.cache.push(Cached {
        key: request.plan.species[0].key.clone(),
        level: request.level,
        mlip: None,
        frame: value.frame,
        result: value.result,
        launch: value.launch,
    });
    request.level = Level::gas(XtbMethod::GXtb);
    let mut fake = Fake::default();
    let mut events = Vec::new();
    calculate(&request, &mut fake, &Cancel::default(), |event| {
        events.push(event)
    })
    .unwrap();
    assert_eq!(fake.species.len(), 1);
    assert!(
        step_values(&events)
            .iter()
            .all(|(_, value)| value.level.method == XtbMethod::GXtb)
    );
}

#[test]
fn mlip_scheme_cache_never_mixes_models_or_weights_digests() {
    use reshiki_xtb_worker::protocol::MlipOpen;

    let level = Level::gas(XtbMethod::Mlip);
    let make_open = |model_id: &str, sha: &str| MlipOpen {
        weights_path: format!("/tmp/{model_id}.safetensors"),
        model_id: model_id.into(),
        model_name: model_id.into(),
        weights_sha256: Some(sha.into()),
        device: reshiki_xtb_worker::protocol::MlipDevice::Auto,
        low_memory: false,
        electronic_properties: None,
        cell_ang: None,
    };
    let open_a = make_open("orbmol-v2-fp16", "aaaa");
    let open_b_model = make_open("orb-v3-conservative-20-omat", "aaaa");
    let open_b_sha = make_open("orbmol-v2-fp16", "bbbb");

    let mut request = request();
    request.level = level;
    let mut cached_value = species_value(0, level);
    if let qcdata::Settings::Xtb(settings) = &mut Arc::make_mut(&mut cached_value.result).settings {
        settings.mlip = Some(Box::new(qcdata::MlipSettings {
            model_id: "orbmol-v2-fp16".into(),
            model_name: "OrbMol-v2".into(),
            weights_sha256: Some("aaaa".into()),
            backend: Some("metal-fp32".into()),
            electronic_properties: None,
        }));
    }

    let mut state = State::default();
    state.report.species.push(cached_value.clone());
    state.cache_value(
        request.plan.species[0].key.clone(),
        level,
        cached_value.frame,
        cached_value.result,
        None,
    );

    // Exact match (same model_id + same weights_sha256) hits the cache.
    let hit = state.request_cache(
        &request.plan,
        level,
        Some(&MlipIdentity::from_open(&open_a)),
        true,
    );
    assert_eq!(hit.len(), 1);

    // Changing starred model_id OR replacing weights digest must never reuse old minima.
    let miss_model = state.request_cache(
        &request.plan,
        level,
        Some(&MlipIdentity::from_open(&open_b_model)),
        true,
    );
    assert!(miss_model.is_empty());

    let miss_sha = state.request_cache(
        &request.plan,
        level,
        Some(&MlipIdentity::from_open(&open_b_sha)),
        true,
    );
    assert!(miss_sha.is_empty());

    // Worker-side cache check also rejects mismatched MLIP identities directly.
    request.cache = hit;
    request.mlip = Some(open_b_model);
    let mut fake = Fake::default();
    calculate(&request, &mut fake, &Cancel::default(), |_| {}).unwrap();
    assert_eq!(fake.species.len(), 1);
}

#[test]
fn a_proven_frame_correspondence_reuses_the_shared_optimized_ts_start() {
    let mut request = request();
    let species = &request.plan.species[0];
    let atoms: Vec<_> = species
        .calculation
        .atoms
        .iter()
        .map(|atom| atom.id)
        .collect();
    let mut value = species_value(0, request.level);
    value.launch = Some(Launch {
        frame: Arc::clone(&value.frame),
        atoms: atoms.iter().copied().map(Some).collect(),
        baseline: science::baseline(&species.calculation, &atoms),
    });
    for reviewed in &mut request.inputs {
        let reviewed = reviewed.as_mut().unwrap().as_mut().unwrap();
        reviewed.document = species.calculation.clone();
        reviewed.plan.start_atoms = atoms.clone();
    }
    request.cache.push(Cached {
        key: species.key.clone(),
        level: request.level,
        mlip: None,
        frame: value.frame,
        result: value.result,
        launch: value.launch,
    });
    let mut fake = Fake::default();
    calculate(&request, &mut fake, &Cancel::default(), |_| {}).unwrap();
    assert!(fake.species.is_empty());
    assert_eq!(fake.optimized_starts, 2);
    // A distinct drawn copy has no established implicit-H correspondence.
    let reviewed = request.inputs[1].as_mut().unwrap().as_mut().unwrap();
    reviewed.plan.start_atoms = vec![9999];
    let mut fake = Fake::default();
    calculate(&request, &mut fake, &Cancel::default(), |_| {}).unwrap();
    assert_eq!(fake.optimized_starts, 1);
}

#[test]
fn cancellation_stops_before_a_ts_or_later_job_is_started() {
    let request = request();
    let mut fake = Fake {
        cancel_after_species: true,
        ..Default::default()
    };
    let cancel = Cancel::default();
    let mut events = Vec::new();
    assert!(calculate(&request, &mut fake, &cancel, |event| events.push(event)).is_err());
    assert!(fake.transitions.is_empty());
    assert!(step_values(&events).is_empty());
}

#[test]
fn missing_ts_review_is_local_and_endpoints_still_complete() {
    let mut request = request();
    request.inputs[0] = Err("Map needs review".into());
    let mut fake = Fake::default();
    let mut events = Vec::new();
    calculate(&request, &mut fake, &Cancel::default(), |event| {
        events.push(event)
    })
    .unwrap();
    let values = step_values(&events);
    assert_eq!(values[0].1.energy, Some(0.));
    assert_eq!(values[0].1.error.as_deref(), Some("Map needs review"));
    assert!(values[0].1.transition_state_requested);
    assert!(values[0].1.ts.is_none());
    assert_eq!(fake.transitions, [request.plan.steps[1].arrow]);
}

#[test]
fn state_retains_finished_values_on_cancel_and_rejects_late_events() {
    let mut state = State::default();
    state.serial = 14;
    state.running = true;
    state.steps = vec![StepStatus::Running, StepStatus::Pending];
    state.report.steps = vec![None, None];
    let value = StepValue::empty(10, Level::gas(XtbMethod::Gfn2Xtb));
    assert!(state.accept(Event {
        serial: 14,
        kind: EventKind::Step { index: 0, value }
    }));
    state.cancel();
    assert!(state.step(0).is_some());
    assert_eq!(state.steps, [StepStatus::Done, StepStatus::Cancelled]);
    assert!(!state.accept(Event {
        serial: 14,
        kind: EventKind::Finished(Ok(()))
    }));
}

#[test]
fn invalid_thermochemistry_never_replaces_a_valid_cached_frequency_check() {
    let frame = Arc::new(Frame {
        numbers: vec![8, 1, 1],
        positions_angstrom: xtb::tests::START.to_vec(),
        isotopes: Vec::new(),
        masses_amu: Vec::new(),
        charge: 0,
        multiplicity: 1,
        drawing_atoms: Vec::new(),
    });
    let report = xtb::tests::optfreq(&frame.positions_angstrom, &frame.positions_angstrom);
    let valid = Arc::new(
        report
            .computed
            .to_calc_result(
                &frame,
                qcdata::Task::Optimize,
                &xtb::run::example_engine(),
                None,
            )
            .unwrap(),
    );
    assert!(transition_thermo(&valid, &frame));
    let mut state = State::default();
    state.cache_value(
        "water".into(),
        Level::gas(XtbMethod::Gfn2Xtb),
        Arc::clone(&frame),
        Arc::clone(&valid),
        None,
    );
    let mut invalid = (*valid).clone();
    invalid.thermo.as_mut().unwrap().temperature_k = 350.;
    state.cache_value(
        "water".into(),
        Level::gas(XtbMethod::Gfn2Xtb),
        Arc::clone(&frame),
        Arc::new(invalid),
        None,
    );
    assert!(Arc::ptr_eq(&state.cache[0].result, &valid));
    let mut imaginary = (*valid).clone();
    imaginary.vibrations.as_mut().unwrap().frequencies_cm1[0] = -100.;
    state.cache_value(
        "water".into(),
        Level::gas(XtbMethod::Gfn2Xtb),
        frame,
        Arc::new(imaginary),
        None,
    );
    assert!(Arc::ptr_eq(&state.cache[0].result, &valid));
}

#[test]
fn native_jobs_check_cancellation_before_any_worker_can_be_spawned() {
    let native = Native {
        executable: PathBuf::from("/this/path/must/not/be/executed"),
        threads: 1,
        mlip: None,
    };
    let cancel = Cancel::default();
    cancel.cancel();
    let input = species_value(0, Level::gas(XtbMethod::Gfn2Xtb));
    let error = native
        .ordinary(
            &input.frame,
            Level::gas(XtbMethod::Gfn2Xtb),
            true,
            false,
            &cancel,
        )
        .unwrap_err();
    assert!(error.contains("canceled"));
}

fn partial_discovered_path() -> DiscoveredPath {
    let value = species_value(0, Level::gas(XtbMethod::Gfn2Xtb));
    DiscoveredPath {
        minima: (0..3)
            .map(|index| DiscoveredMinimum {
                drawn: None,
                frame: Arc::clone(&value.frame),
                energy_hartree: -1. + index as f64 * 0.01,
                gibbs_correction_hartree: None,
            })
            .collect(),
        order: vec![0, 2, 1],
        segments: Vec::new(),
        gaps: vec![
            DiscoveredGap {
                reactant: 0,
                product: 2,
                reason: "The remaining elementary step was not verified".into(),
            },
            DiscoveredGap {
                reactant: 2,
                product: 1,
                reason: "The remaining elementary step was not verified".into(),
            },
        ],
        diagnostics: vec!["Relaxed an actual valley image".into()],
    }
}

#[test]
fn discovered_steps_never_reuse_the_global_saddle_as_a_headline_barrier() {
    let mut request = request();
    request.retry = Some(0);
    request.options[0].free_barrier = true;
    let mut fake = Fake {
        discovered: Some(partial_discovered_path()),
        thermo: true,
        ..Fake::default()
    };
    let mut events = Vec::new();
    calculate(&request, &mut fake, &Cancel::default(), |event| {
        events.push(event)
    })
    .unwrap();
    let values = step_values(&events);
    let value = values.last().unwrap().1;
    assert!(value.ts.is_some());
    assert!(value.discovered.is_some());
    assert!(value.barrier.is_none());
    assert!(value.free_barrier.is_none());
    assert!(value.error.as_ref().unwrap().contains("unresolved gap"));
}

#[test]
fn cancellation_publishes_discovered_minima_and_gaps_before_stopping_the_queue() {
    let request = request();
    let mut fake = Fake {
        discovered: Some(partial_discovered_path()),
        cancel_after_ts: true,
        ..Fake::default()
    };
    let cancel = Cancel::default();
    let mut events = Vec::new();
    let error = calculate(&request, &mut fake, &cancel, |event| events.push(event)).unwrap_err();
    assert!(error.contains("canceled"));
    assert_eq!(fake.transitions.len(), 1);
    let values = step_values(&events);
    let value = values
        .iter()
        .find_map(|(_, value)| value.discovered.as_ref())
        .unwrap();
    assert_eq!(value.order, [0, 2, 1]);
    assert_eq!(value.minima.len(), 3);
    assert_eq!(
        value.gaps[0].reason,
        "The remaining elementary step was not verified"
    );
}

fn running_scheme_app() -> (crate::app::App, Plan) {
    use crate::app::xtb::ts::scheme::Action;

    let (doc, plan) = plan::example();
    let (mut app, _) = crate::app::App::new();
    app.tab.doc = doc;
    app.tab.selected = plan.arrows.clone();
    app.tab.busy = false;
    let _ = app.update(Action::Open.into());
    let work = &mut app.tab.xtb.scheme.as_mut().unwrap().work;
    work.serial = 14;
    work.running = true;
    work.cancel = Some(Cancel::default());
    work.steps = vec![StepStatus::Running, StepStatus::Pending];
    work.report.steps = vec![None, None];
    (app, plan)
}

#[test]
fn cancel_action_drains_the_current_arrows_partial_discoveries() {
    use crate::app::xtb::ts::scheme::Action;

    let (mut app, plan) = running_scheme_app();
    let mut value = StepValue::empty(plan.steps[0].arrow, Level::gas(XtbMethod::Gfn2Xtb));
    let mut path = partial_discovered_path();
    let saddle = species_value(0, Level::gas(XtbMethod::Gfn2Xtb));
    path.segments.push(DiscoveredSegment {
        reactant: 0,
        product: 2,
        ts: saddle.result,
        frames: vec![saddle.frame],
    });
    path.gaps.retain(|gap| gap.reactant != 0);
    value.discovered = Some(path);
    let partial = Event {
        serial: 14,
        kind: EventKind::Step { index: 0, value },
    };
    let _ = app.update(Action::Cancel.into());
    assert!(!app.xtb_scheme_running());
    assert!(app.status.contains("canceled"));
    let _ = app.update(Action::Event(Box::new(partial.clone())).into());
    let work = &app.tab.xtb.scheme.as_ref().unwrap().work;
    let discovered = work.step(0).unwrap().discovered.as_ref().unwrap();
    assert_eq!(discovered.minima.len(), 3);
    assert_eq!(discovered.segments.len(), 1);
    assert_eq!(discovered.gaps.len(), 1);
    assert_eq!(work.steps, [StepStatus::Cancelled, StepStatus::Cancelled]);
    assert!(!work.accepts(&Event {
        serial: 14,
        kind: EventKind::Progress(Progress {
            step: 0,
            species: None,
            label: "late progress".into(),
            completed_species: 0,
            total_species: 0,
            stage: None,
        }),
    }));
    app.status = "The user's next action".into();
    let _ = app.update(
        Action::Event(Box::new(Event {
            serial: 14,
            kind: EventKind::Finished(Err("Scheme calculation canceled".into())),
        }))
        .into(),
    );
    let work = &app.tab.xtb.scheme.as_ref().unwrap().work;
    assert!(work.step(0).unwrap().discovered.is_some());
    assert!(
        work.error.is_none(),
        "a user cancellation is not a failed run"
    );
    assert!(!work.accepts(&partial), "finishing closes the drain window");
    assert_eq!(app.status, "The user's next action");
}

#[test]
fn a_new_run_invalidates_the_canceled_runs_pending_results() {
    let mut work = State::default();
    work.serial = 14;
    work.running = true;
    work.steps = vec![StepStatus::Running];
    work.report.steps = vec![None];
    let stale = Event {
        serial: 14,
        kind: EventKind::Step {
            index: 0,
            value: StepValue::empty(10, Level::gas(XtbMethod::Gfn2Xtb)),
        },
    };
    work.stop();
    assert!(work.accepts(&stale));
    // start() invalidates the previous serial before installing its new run.
    work.cancel();
    work.running = true;
    let current = Event {
        serial: work.serial,
        kind: EventKind::Step {
            index: 0,
            value: StepValue::empty(11, Level::gas(XtbMethod::Gfn2Xtb)),
        },
    };
    assert!(work.accept(current));
    assert!(!work.accept(stale));
    assert_eq!(work.step(0).unwrap().arrow, 11);
}

#[test]
fn a_chemistry_edit_rejects_the_cancel_drain_without_replacing_the_users_status() {
    use crate::app::xtb::ts::scheme::Action;

    let (mut app, plan) = running_scheme_app();
    let mut value = StepValue::empty(plan.steps[0].arrow, Level::gas(XtbMethod::Gfn2Xtb));
    value.discovered = Some(partial_discovered_path());
    let partial = Event {
        serial: 14,
        kind: EventKind::Step { index: 0, value },
    };
    let _ = app.update(Action::Cancel.into());
    app.tab.doc.atoms[0].charge += 1;
    app.tab.revision += 1;
    app.status = "The user's next action".into();
    let _ = app.update(Action::Event(Box::new(partial.clone())).into());
    let work = &app.tab.xtb.scheme.as_ref().unwrap().work;
    assert!(work.step(0).is_none());
    assert!(!work.accepts(&partial));
    assert_eq!(app.status, "The user's next action");
}

#[test]
fn free_barrier_request_survives_the_partial_electronic_endpoint_event() {
    let mut request = distinct_request();
    request.options[0] = StepOptions {
        reaction_energy: true,
        barrier: false,
        free_energy: true,
        free_barrier: true,
    };
    request.options[1] = StepOptions {
        reaction_energy: false,
        barrier: false,
        free_energy: false,
        free_barrier: false,
    };
    let mut fake = Fake {
        cancel_hessian: Some(1),
        thermo: true,
        ..Default::default()
    };
    let mut events = Vec::new();
    assert!(
        calculate(&request, &mut fake, &Cancel::default(), |event| events
            .push(event))
        .is_err()
    );
    let value = events
        .iter()
        .find_map(|event| match event {
            EventKind::Endpoints { index: 0, value } => Some(value),
            _ => None,
        })
        .unwrap();
    assert!(value.transition_state_requested);
    assert!(value.ts.is_none());
    assert!(value.energy.is_some());
    assert!(value.gibbs.is_none());
    assert!(fake.transitions.is_empty());
}

thread_local! {
    static FAKE_RUN: std::cell::Cell<Option<Fake>> = const { std::cell::Cell::new(None) };
}

pub(super) fn take_fake_run(
    request: &Request,
    cancel: &Cancel,
) -> Option<mpsc::UnboundedReceiver<Event>> {
    let mut fake = FAKE_RUN.take()?;
    let (tx, rx) = mpsc::unbounded();
    let serial = request.serial;
    let result = calculate(request, &mut fake, cancel, |kind| {
        tx.unbounded_send(Event { serial, kind }).unwrap();
    });
    tx.unbounded_send(Event {
        serial,
        kind: EventKind::Finished(result),
    })
    .unwrap();
    Some(rx)
}

#[test]
fn calculate_cycle_uses_the_resting_intermediate_and_tracks_the_authored_cycle() {
    use crate::app::Message;
    use crate::app::xtb::ts::{
        profile,
        scheme::{Action, PathSource, Quantity},
    };
    use iced::Task;

    let (mut app, _) = crate::app::App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let centers = [(0., -220.), (240., 140.), (-280., 150.)];
    let bonds = [
        [(0, 1), (1, 2), (2, 3)],
        [(0, 1), (1, 2), (1, 3)],
        [(0, 1), (1, 3), (3, 2)],
    ];
    let mut selected = Vec::new();
    for ((x, y), bonds) in centers.into_iter().zip(bonds) {
        let atoms = ["C", "C", "C", "O"].map(|element| {
            let index = selected.len() % 4;
            let id = doc.add_atom(
                element,
                Point::new(x + 31. * index as f32, y + 15. * (index % 2) as f32),
            );
            selected.push(id);
            id
        });
        for (a, b) in bonds {
            doc.add_bond(atoms[a], atoms[b], 1, "plain");
        }
    }
    let (cycle, _) = reshiki::cycles::make(doc, &selected).unwrap();
    let cycle_data = doc
        .graphics
        .iter()
        .find(|g| g.id == cycle)
        .unwrap()
        .cycle
        .as_ref()
        .unwrap();
    let resting = cycle_data.intermediates[1].clone();
    reshiki::reactions::set_resting_state(doc, &resting, true);
    app.tab.selected = vec![cycle];
    let entry = app
        .context_commands()
        .into_iter()
        .find(|entry| entry.menu == "Calculate cycle…")
        .unwrap();
    assert!(entry.enabled);
    let _ = app.update(entry.message);
    assert!(app.scheme_sheet_visible(), "{}", app.status);
    for index in 0..3 {
        let _ = app.update(Action::Toggle(index, Quantity::Barrier).into());
    }
    FAKE_RUN.set(Some(Fake {
        energies: vec![-1., -1.02, -0.98],
        ..Default::default()
    }));
    let task = app.update(Action::Run.into());
    iced::futures::executor::block_on(async {
        let mut pending: Vec<Task<Message>> = vec![task];
        while let Some(task) = pending.pop() {
            if let Some(mut stream) = iced_runtime::task::into_stream(task) {
                while let Some(event) = stream.next().await {
                    if let iced_runtime::Action::Output(message) = event {
                        pending.push(app.update(message));
                    }
                }
            }
        }
    });
    assert!(app.status.starts_with("Cycle complete"), "{}", app.status);
    assert_eq!(app.tab.xtb.palette.view, xtb::results::View::Path);
    assert!(app.xtb_scheme_selected() && app.xtb_scheme_current());
    let figure = app.xtb_path_profile(PathSource::Scheme).unwrap();
    assert_eq!(figure.source, Some(cycle));
    assert_eq!(figure.cycle_steps, [0, 1, 2]);
    assert_eq!(figure.states.len(), 4);
    assert!(figure.steps.iter().all(|step| step.source.is_none()));
    assert_eq!(figure.states[1].energy_kcal, 0.);
    assert!(figure.states[0].energy_kcal > 0.);
    assert_eq!(figure.reference.as_ref().unwrap().label, "Resting state");
    assert!(app.tab.doc.arrows.is_empty() && app.tab.doc.reactions.is_empty());

    let temporary = app.tab.xtb.scheme.as_ref().unwrap().plan.arrows[0];
    let before = app.tab.doc.clone();
    let unrelated = app.tab.doc.add_atom("Ne", Point::new(1200., 1200.));
    assert_eq!(unrelated, temporary);
    app.changed(before);
    assert!(app.xtb_scheme_current());
    assert!(profile::source_current(&app.tab.doc, &figure));

    app.inspector_open = false;
    app.viewport = iced::Size::new(850., 460.);
    app.guides.rulers = true;
    app.tab.camera.zoom = 2.;
    let _ = app.update(Action::Place(PathSource::Scheme).into());
    assert!(app.inspector_open);
    assert_eq!(app.viewport.width, 850. - app.inspector_width());
    assert!(app.tab.camera.zoom < 2.);
    let (lo, hi) = reshiki::scene::selection_bounds(&app.tab.doc, &app.tab.selected).unwrap();
    let paper = app.guides.paper(iced::Rectangle::with_size(app.viewport));
    let visible = iced::Rectangle::with_size(paper.size());
    for corner in [lo, hi] {
        assert!(visible.contains(app.tab.camera.screen(corner, paper)));
    }
    let reopened = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let placed = reopened
        .graphics
        .last()
        .unwrap()
        .energy_profile
        .as_deref()
        .unwrap();
    assert_eq!(placed, &figure);
    assert!(profile::source_current(&reopened, placed));

    let before = app.tab.doc.clone();
    app.tab.doc.atom_mut(resting[0]).unwrap().isotope = 13;
    app.changed(before);
    assert!(!app.xtb_scheme_current());
    assert!(!profile::source_current(&app.tab.doc, placed));
    assert!(app.xtb_path_profile(PathSource::Scheme).is_none());
}

fn frame_with_state(numbers: Vec<u8>, positions: Vec<[f64; 3]>, charge: i32) -> Arc<Frame> {
    Arc::new(Frame {
        numbers,
        positions_angstrom: positions,
        isotopes: Vec::new(),
        masses_amu: Vec::new(),
        charge,
        multiplicity: 1,
        drawing_atoms: Vec::new(),
    })
}

fn cached_species(
    doc: &Document,
    key: String,
    level: Level,
    frame: Arc<Frame>,
    atoms: Vec<Option<u64>>,
    energy: f64,
) -> Cached {
    let mut computed = xtb::run::example_computed(energy, 1.);
    computed.method = driver::worker_method(level.method);
    computed.settings.charge = frame.charge;
    computed.settings.uhf = frame.multiplicity.saturating_sub(1);
    let mut result = computed
        .to_calc_result(
            &frame,
            qcdata::Task::Optimize,
            &xtb::run::example_engine(),
            None,
        )
        .unwrap();
    result.status = qcdata::Status::Converged;
    result.energy_hartree = Some(energy);
    if let qcdata::Settings::Xtb(settings) = &mut result.settings {
        settings.convergence = Some(qcdata::Convergence::Tight);
    }
    let ids: Vec<_> = atoms.iter().flatten().copied().collect();
    let launch = Launch {
        frame: Arc::clone(&frame),
        atoms,
        baseline: science::baseline(doc, &ids),
    };
    Cached {
        key,
        level,
        mlip: None,
        frame,
        result: Arc::new(result),
        launch: Some(launch),
    }
}

/// Authored two-step scheme whose first step is SN2 (Cl⁻ + CH₃Br → CH₃Cl + Br⁻)
/// followed by CH₃Cl → CH₃Cl (endpoint-only second step).
fn sn2_multistep_scheme() -> (Document, Plan, [u64; 2], [u64; 7]) {
    let mut doc = Document::default();
    let cl_r = doc.add_atom("Cl", Point::new(0., 0.));
    doc.atom_mut(cl_r).unwrap().charge = -1;
    doc.atom_mut(cl_r).unwrap().no_implicit = true;
    doc.atom_mut(cl_r).unwrap().map_num = 1;

    let c_r = doc.add_atom("C", Point::new(80., 0.));
    let br_r = doc.add_atom("Br", Point::new(112., 0.));
    doc.add_bond(c_r, br_r, 1, "plain");
    doc.atom_mut(c_r).unwrap().map_num = 2;
    doc.atom_mut(br_r).unwrap().map_num = 3;

    let c_m = doc.add_atom("C", Point::new(320., 0.));
    let cl_m = doc.add_atom("Cl", Point::new(352., 0.));
    doc.add_bond(c_m, cl_m, 1, "plain");
    doc.atom_mut(c_m).unwrap().map_num = 2;
    doc.atom_mut(cl_m).unwrap().map_num = 1;

    let br_m = doc.add_atom("Br", Point::new(420., 0.));
    doc.atom_mut(br_m).unwrap().charge = -1;
    doc.atom_mut(br_m).unwrap().no_implicit = true;
    doc.atom_mut(br_m).unwrap().map_num = 3;

    let c_p = doc.add_atom("C", Point::new(620., 0.));
    let cl_p = doc.add_atom("Cl", Point::new(652., 0.));
    doc.add_bond(c_p, cl_p, 1, "plain");

    let first = doc.next_id();
    doc.arrows.push(Arrow::new(
        first,
        Point::new(160., 0.),
        Point::new(260., 0.),
        Default::default(),
        Default::default(),
    ));
    let mut r1 = Reaction::new(first);
    r1.reactants = vec![
        Participant {
            atoms: vec![cl_r],
            coefficient: 1,
        },
        Participant {
            atoms: vec![c_r, br_r],
            coefficient: 1,
        },
    ];
    r1.products = vec![
        Participant {
            atoms: vec![c_m, cl_m],
            coefficient: 1,
        },
        Participant {
            atoms: vec![br_m],
            coefficient: 1,
        },
    ];
    doc.reactions.push(r1);

    let second = doc.next_id();
    doc.arrows.push(Arrow::new(
        second,
        Point::new(470., 0.),
        Point::new(560., 0.),
        Default::default(),
        Default::default(),
    ));
    let mut r2 = Reaction::new(second);
    r2.reactants = vec![Participant {
        atoms: vec![c_m, cl_m],
        coefficient: 1,
    }];
    r2.products = vec![Participant {
        atoms: vec![c_p, cl_p],
        coefficient: 1,
    }];
    doc.reactions.push(r2);

    let plan = Plan::read(&doc, &[first, second]).unwrap();
    (
        doc,
        plan,
        [first, second],
        [cl_r, c_r, br_r, c_m, cl_m, br_m, c_p],
    )
}

#[test]
fn native_two_to_two_transition_start_builds_and_reuses_encounter_complex() {
    let mut doc = Document::default();
    let o = doc.add_atom("O", Point::new(0., 0.));
    let n = doc.add_atom("N", Point::new(80., 0.));
    let water = (
        frame_with_state(
            vec![8, 1, 1],
            vec![[0., 0., 0.], [0.96, 0., 0.], [-0.24, 0.93, 0.]],
            0,
        ),
        vec![Some(o), None, None],
    );
    let ammonia = (
        frame_with_state(
            vec![7, 1, 1, 1],
            vec![
                [0., 0., 0.],
                [0., -0.38, 0.95],
                [0.82, -0.38, -0.48],
                [-0.82, -0.38, -0.48],
            ],
            0,
        ),
        vec![Some(n), None, None, None],
    );
    let ts_plan = TsPlan {
        start: Side::Reactant,
        start_atoms: vec![o, n],
        mapped: vec![1, 2],
        mapped_hydrogens: vec![],
        dihydrogen: None,
        form: vec![],
        break_: vec![],
        hydrogen_moves: vec![(o, n)],
        shape: (2, 2),
        drawn_charges: (0, 0),
        atoms: 7,
    };
    let mut ts_input = TsInput {
        document: doc.clone(),
        plan: ts_plan.clone(),
        images: 10,
        charge: 0,
        multiplicity: 1,
        automatic: false,
    };
    let native = Native {
        executable: PathBuf::from("/this/path/must/not/be/executed"),
        threads: 1,
        mlip: None,
    };
    let level = Level::gas(XtbMethod::Gfn2Xtb);
    let (launch, placed_hydrogens) = native
        .transition_start(
            &ts_input,
            TransitionStart::Encounter(Ok(vec![
                Reactant::Optimized(water.clone()),
                Reactant::Optimized(ammonia.clone()),
            ])),
            level,
            false,
            &Cancel::default(),
        )
        .unwrap();
    assert!(launch.atoms.contains(&Some(o)));
    assert!(launch.atoms.contains(&Some(n)));
    assert_eq!(launch.atoms.len(), 7);
    assert_eq!(placed_hydrogens.len(), 1);
    let [donor, hydrogen, acceptor] = placed_hydrogens[0];
    assert_eq!(launch.atoms[donor], Some(o));
    assert_eq!(launch.frame.numbers[hydrogen], 1);
    assert_eq!(launch.atoms[acceptor], Some(n));

    // When a fitting encounter complex already lives in the reviewed document,
    // transition_start reuses it directly without rebuilding from reactant frames.
    let existing =
        reshiki::ts_search::encounter::model(&doc, &[water, ammonia], &ts_plan, level, false)
            .unwrap();
    ts_input.document.models.push(existing);
    let (reused, reused_hydrogens) = native
        .transition_start(
            &ts_input,
            TransitionStart::Encounter(Err("missing reactant".into())),
            level,
            false,
            &Cancel::default(),
        )
        .unwrap();
    assert_eq!(reused.frame.hash(), launch.frame.hash());
    assert_eq!(reused_hydrogens, placed_hydrogens);

    // Changing free_energy invalidates the existing complex; without exact
    // reactant frames, transition_start surfaces the diagnostic rather than
    // falling back to single-molecule launch.
    let error = native
        .transition_start(
            &ts_input,
            TransitionStart::Encounter(Err("missing reactant".into())),
            level,
            true,
            &Cancel::default(),
        )
        .unwrap_err();
    assert_eq!(error, "missing reactant");
}

#[test]
fn multistep_two_to_two_step_uses_separated_reactants_and_retains_after_save() {
    sn2_encounter(false);
}

#[test]
fn a_shared_minimum_uses_the_current_reactant_drawing_for_the_barrier() {
    sn2_encounter(true);
}

fn sn2_encounter(repeated: bool) {
    use crate::app::xtb::ts::scheme::Action;

    let (mut doc, plan, [first, _], [cl_r, c_r, br_r, c_m, cl_m, br_m, _]) = sn2_multistep_scheme();
    // A different drawing supplied the cached methyl bromide energy. Its
    // bromine comes first and one hydrogen is explicit.
    let copy = repeated.then(|| {
        let br = doc.add_atom("Br", Point::new(700., 80.));
        let c = doc.add_atom("C", Point::new(732., 80.));
        let h = doc.add_atom("H", Point::new(764., 80.));
        doc.add_bond(br, c, 1, "plain");
        doc.add_bond(c, h, 1, "plain");
        (br, c, h)
    });
    let review_doc = plan::review_document(&plan, 0, &doc).unwrap();
    let ts_plan = reshiki::reactions::ts_plan::plan(&review_doc, first).unwrap();
    assert_eq!(ts_plan.shape, (2, 2));
    let ts_input = TsInput {
        document: review_doc,
        plan: ts_plan,
        images: 10,
        charge: -1,
        multiplicity: 1,
        automatic: false,
    };

    let level = Level::gas(XtbMethod::Gfn2Xtb);
    let find_species = |atom: u64| {
        plan.species
            .iter()
            .position(|species| species.instances.iter().any(|ids| ids.contains(&atom)))
            .unwrap()
    };
    let s_cl = find_species(cl_r);
    let s_ch3br = find_species(c_r);
    let s_ch3cl = find_species(c_m);
    let s_br = find_species(br_m);

    let cl_energy = -1.19;
    let ch3br_energy = -2.30;
    let ch3cl_energy = -2.40;
    let br_energy = -1.15;
    let ts_energy = -3.40;
    let mut cache = vec![
        cached_species(
            &doc,
            plan.species[s_cl].key.clone(),
            level,
            frame_with_state(vec![17], vec![[0., 0., 0.]], -1),
            vec![Some(cl_r)],
            cl_energy,
        ),
        cached_species(
            &doc,
            plan.species[s_ch3br].key.clone(),
            level,
            frame_with_state(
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
            vec![Some(c_r), Some(br_r), None, None, None],
            ch3br_energy,
        ),
        cached_species(
            &doc,
            plan.species[s_ch3cl].key.clone(),
            level,
            frame_with_state(
                vec![6, 17, 1, 1, 1],
                vec![
                    [0., 0., 0.],
                    [1.78, 0., 0.],
                    [-0.36, 1.03, 0.],
                    [-0.36, -0.52, 0.89],
                    [-0.36, -0.52, -0.89],
                ],
                0,
            ),
            vec![Some(c_m), Some(cl_m), None, None, None],
            ch3cl_energy,
        ),
        cached_species(
            &doc,
            plan.species[s_br].key.clone(),
            level,
            frame_with_state(vec![35], vec![[0., 0., 0.]], -1),
            vec![Some(br_m)],
            br_energy,
        ),
    ];

    let instance = copy.map(|(br, c, h)| {
        let frame = Arc::clone(&cache[1].frame);
        let atoms = cache[1].launch.as_ref().unwrap().atoms.clone();
        let mut other = (*frame).clone();
        other.numbers.swap(0, 1);
        other.positions_angstrom.swap(0, 1);
        cache[1] = cached_species(
            &doc,
            plan.species[s_ch3br].key.clone(),
            level,
            Arc::new(other),
            vec![Some(br), Some(c), Some(h), None, None],
            ch3br_energy,
        );
        (frame, atoms)
    });
    let mut options = vec![StepOptions::default(); 2];
    options[1].barrier = false;
    let req = Request {
        drawings: Drawings::new(&doc),
        plan: plan.clone(),
        options,
        level,
        inputs: vec![Ok(Some(ts_input)), Ok(None)],
        threads: 1,
        retry: None,
        cache,
        serial: 7,
        mlip: None,
    };
    let mut fake = Fake {
        instance,
        ts_energy: Some(ts_energy),
        ..Default::default()
    };
    let mut events = Vec::new();
    calculate(&req, &mut fake, &Cancel::default(), |event| {
        events.push(event);
    })
    .unwrap();

    assert!(fake.instance.is_none());
    assert!(fake.species.is_empty());
    assert_eq!(fake.transitions, [first]);
    assert_eq!(
        fake.encounter_starts,
        [Ok(vec![
            vec![Some(cl_r)],
            vec![Some(c_r), Some(br_r), None, None, None],
        ])]
    );
    assert!(events.iter().any(|event| matches!(
        event,
        EventKind::Progress(Progress { step: 0, label, .. }) if label == "Building encounter complex"
    )));

    let expected_barrier = (ts_energy - (cl_energy + ch3br_energy)) * qcdata::KCAL_PER_HARTREE;
    let expected_energy =
        ((ch3cl_energy + br_energy) - (cl_energy + ch3br_energy)) * qcdata::KCAL_PER_HARTREE;
    let step0 = step_values(&events)
        .into_iter()
        .find_map(|(index, value)| (index == 0).then_some(value))
        .unwrap();
    assert!(step0.error.is_none(), "{:?}", step0.error);
    assert!((step0.barrier.unwrap() - expected_barrier).abs() < 1e-8);
    assert!((step0.energy.unwrap() - expected_energy).abs() < 1e-8);

    // Feed the completed events into App, save to the document, serialize and
    // reopen to verify retention of the 2→2 saddle and separated reference.
    let (mut app, _) = crate::app::App::new();
    app.tab.busy = false;
    app.tab.doc = doc;
    app.tab.selected = plan.arrows.clone();
    let _ = app.update(Action::Open.into());
    let state = app.tab.xtb.scheme.as_mut().unwrap();
    state.sheet = false;
    state.work.serial = 7;
    state.work.running = true;
    state.work.steps = vec![StepStatus::Pending; 2];
    state.work.report.steps = vec![None; 2];
    for kind in events {
        assert!(state.work.accept(Event { serial: 7, kind }));
    }
    assert!(state.work.accept(Event {
        serial: 7,
        kind: EventKind::Finished(Ok(())),
    }));
    app.xtb_store_scheme(false);
    assert!(!app.error, "{}", app.status);

    let reopened = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let (saved, stale) = reshiki::reaction_profile::saved_arrow_search(&reopened, first).unwrap();
    assert!(
        !stale,
        "saved 2→2 scheme saddle must remain current after reopen"
    );
    let link = reopened
        .science
        .results
        .iter()
        .find(|stored| Arc::ptr_eq(&stored.result, saved))
        .and_then(|stored| reopened.science.attachment(stored.attachment))
        .unwrap();
    assert!(reshiki::calculation_result::same_drawn_atoms(
        &link.atoms,
        &[cl_r, c_r, br_r]
    ));
    let (saved_barrier, saved_free) =
        reshiki::reaction_energy::saved_separated_barrier(saved).unwrap();
    assert!((saved_barrier - expected_barrier).abs() < 1e-6);
    assert!(saved_free.is_none());
    let saved_endpoints =
        reshiki::reaction_energy::EndpointResult::saved_separated(&reopened, saved).unwrap();
    assert!((saved_endpoints.totals.energy - expected_energy).abs() < 1e-6);
    assert_eq!(
        [
            saved_endpoints.frames[0].len(),
            saved_endpoints.frames[1].len()
        ],
        [2, 2]
    );
}

#[test]
fn two_to_two_without_exact_drawing_reactant_reports_diagnostic_and_keeps_endpoints() {
    let (doc, plan, [first, _], [cl_r, c_r, br_r, c_m, cl_m, br_m, _]) = sn2_multistep_scheme();
    let review_doc = plan::review_document(&plan, 0, &doc).unwrap();
    let ts_plan = reshiki::reactions::ts_plan::plan(&review_doc, first).unwrap();
    let ts_input = TsInput {
        document: review_doc,
        plan: ts_plan,
        images: 10,
        charge: -1,
        multiplicity: 1,
        automatic: false,
    };
    let level = Level::gas(XtbMethod::Gfn2Xtb);
    let find_species = |atom: u64| {
        plan.species
            .iter()
            .position(|species| species.instances.iter().any(|ids| ids.contains(&atom)))
            .unwrap()
    };
    // Omit a launch for Cl⁻ so no exact drawing-atom correspondence exists for
    // the first reactant, while all species energies are still available.
    let s_cl = find_species(cl_r);
    let s_ch3br = find_species(c_r);
    let s_ch3cl = find_species(c_m);
    let s_br = find_species(br_m);
    let mut cl_without_launch = cached_species(
        &doc,
        plan.species[s_cl].key.clone(),
        level,
        frame_with_state(vec![17], vec![[0., 0., 0.]], -1),
        vec![Some(cl_r)],
        -1.20,
    );
    cl_without_launch.launch = None;
    let cache = vec![
        cl_without_launch,
        cached_species(
            &doc,
            plan.species[s_ch3br].key.clone(),
            level,
            frame_with_state(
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
            vec![Some(c_r), Some(br_r), None, None, None],
            -2.30,
        ),
        cached_species(
            &doc,
            plan.species[s_ch3cl].key.clone(),
            level,
            frame_with_state(
                vec![6, 17, 1, 1, 1],
                vec![
                    [0., 0., 0.],
                    [1.78, 0., 0.],
                    [-0.36, 1.03, 0.],
                    [-0.36, -0.52, 0.89],
                    [-0.36, -0.52, -0.89],
                ],
                0,
            ),
            vec![Some(c_m), Some(cl_m), None, None, None],
            -2.40,
        ),
        cached_species(
            &doc,
            plan.species[s_br].key.clone(),
            level,
            frame_with_state(vec![35], vec![[0., 0., 0.]], -1),
            vec![Some(br_m)],
            -1.15,
        ),
    ];
    let mut options = vec![StepOptions::default(); 2];
    options[1].barrier = false;
    let req = Request {
        drawings: Drawings::new(&doc),
        plan,
        options,
        level,
        inputs: vec![Ok(Some(ts_input)), Ok(None)],
        threads: 1,
        retry: None,
        cache,
        serial: 9,
        mlip: None,
    };
    let mut fake = Fake::default();
    let mut events = Vec::new();
    calculate(&req, &mut fake, &Cancel::default(), |event| {
        events.push(event);
    })
    .unwrap();
    assert_eq!(fake.encounter_starts.len(), 1);
    let Err(reason) = &fake.encounter_starts[0] else {
        panic!("expected missing exact drawing-atom reactant diagnostic");
    };
    assert!(
        reason.contains("Can't build the encounter complex"),
        "{reason}"
    );

    let values = step_values(&events);
    let step0 = values.iter().find(|(index, _)| *index == 0).unwrap().1;
    let step1 = values.iter().find(|(index, _)| *index == 1).unwrap().1;
    assert!(step0.energy.is_some());
    assert!(step0.barrier.is_none());
    assert!(step0.ts.is_none());
    assert!(
        step0
            .error
            .as_deref()
            .is_some_and(|error| error.contains("Can't build the encounter complex"))
    );
    assert!(step1.energy.is_some());
    assert!(step1.error.is_none());
}
