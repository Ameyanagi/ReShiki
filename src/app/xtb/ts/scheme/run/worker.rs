use super::{super::plan::Step, *};
use crate::app::xtb::level::Level;
use crate::app::xtb::ts::{self as transition, job};
use crate::app::xtb::{CalcTask, state};
use iced::futures::{StreamExt, channel::mpsc};
use reshiki::{
    geometry::{Client, ForceField, Mode, Prepared},
    qcdata,
    reaction_energy::ReactantFrame,
    reaction_profile::run::encounter_start,
    reactions::{self, ts_plan::Side},
    science::{self, Launch},
    ts_search::{finish_scheme_report, launch::drawn_bonds},
    xtb_data::arrow as arrow_data,
};
use reshiki_xtb_jobs::run as driver;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::{Duration, Instant},
};

pub(super) struct Request {
    pub(super) drawings: Drawings,
    pub plan: Plan,
    pub options: Vec<StepOptions>,
    pub level: Level,
    pub inputs: Vec<Result<Option<TsInput>, String>>,
    pub threads: u32,
    pub retry: Option<usize>,
    pub cache: Vec<Cached>,
    pub serial: u64,
    pub mlip: Option<reshiki_xtb_worker::protocol::MlipOpen>,
}

pub(super) fn start(request: Request, cancel: Cancel) -> mpsc::UnboundedReceiver<Event> {
    #[cfg(test)]
    if let Some(events) = tests::take_fake_run(&request, &cancel) {
        return events;
    }
    let (tx, rx) = mpsc::unbounded();
    let serial = request.serial;
    let failure_tx = tx.clone();
    let spawned = std::thread::Builder::new()
        .name("xtb-scheme".into())
        .spawn(move || {
            let result = std::env::current_exe()
                .map_err(|error| error.to_string())
                .and_then(|executable| {
                    let mut backend = Native {
                        executable,
                        threads: request.threads,
                        mlip: request.mlip.clone(),
                    };
                    calculate(&request, &mut backend, &cancel, |kind| {
                        if tx.unbounded_send(Event { serial, kind }).is_err() {
                            cancel.cancel();
                        }
                    })
                });
            let _ = tx.unbounded_send(Event {
                serial,
                kind: EventKind::Finished(result),
            });
            tx.close_channel();
        });
    if let Err(error) = spawned {
        let _ = failure_tx.unbounded_send(Event {
            serial,
            kind: EventKind::Finished(Err(error.to_string())),
        });
        failure_tx.close_channel();
    }
    rx
}

struct SpeciesComputed {
    value: SpeciesValue,
    warning: Option<String>,
}

enum SpeciesFailure {
    Calculation(String),
    Stereo(String),
}

impl From<String> for SpeciesFailure {
    fn from(reason: String) -> Self {
        Self::Calculation(reason)
    }
}

impl SpeciesFailure {
    fn reason(&self) -> &str {
        match self {
            Self::Calculation(reason) | Self::Stereo(reason) => reason,
        }
    }
}

struct TransitionComputed {
    result: Arc<CalcResult>,
    frames: Vec<Arc<Frame>>,
    launch: Launch,
    discovered: Option<DiscoveredPath>,
}

struct SpeciesJob<'a> {
    index: usize,
    species: &'a super::super::plan::Species,
    level: Level,
    frequencies: bool,
    cached: Option<SpeciesValue>,
}

enum Reactant {
    Optimized(ReactantFrame),
    /// The shared minimum uses another drawing's atom order. Prepare this
    /// instance only if the search needs a new encounter complex.
    Instance {
        atoms: Vec<u64>,
        charge: i32,
        multiplicity: u32,
    },
}

enum TransitionStart {
    /// Single-molecule start (1→1, 1→2, 2→1): exact optimized geometry when
    /// available, otherwise launched from `input.document`.
    Single(Option<Launch>),
    /// A fitting saved complex takes precedence over preparing the two reactants.
    Encounter(Result<Vec<Reactant>, String>),
}

struct TransitionJob<'a> {
    drawings: Drawings,
    input: &'a TsInput,
    start: TransitionStart,
    arrow: u64,
    level: Level,
    free: bool,
}

/// Queue policy is independent of native execution so fake jobs exercise cache,
/// partial failure, retry and cancellation without chemistry timing assumptions.
trait Backend {
    /// Publish the electronic minimum before starting a requested Hessian.
    fn species(
        &mut self,
        job: SpeciesJob<'_>,
        cancel: &Cancel,
        minimum: &mut dyn FnMut(&SpeciesValue),
    ) -> Result<SpeciesComputed, SpeciesFailure>;
    fn transition(
        &mut self,
        job: TransitionJob<'_>,
        cancel: &Cancel,
        progress: &mut dyn FnMut(job::Progress),
    ) -> Result<TransitionComputed, String>;
}

fn checked(cancel: &Cancel) -> Result<(), String> {
    if cancel.is_cancelled() {
        Err("Scheme calculation canceled".into())
    } else {
        Ok(())
    }
}

fn has_thermo(value: &SpeciesValue) -> bool {
    transition_thermo(&value.result, &value.frame)
}

/// Identity-based reuse only: chemically equal drawings with different IDs do
/// not establish a correspondence for implicit H atoms or stereochemistry.
fn optimized_molecule<'a>(
    document: &Document,
    atoms: &[u64],
    state: Option<(i32, u32)>,
    values: impl IntoIterator<Item = &'a SpeciesValue>,
) -> Option<Launch> {
    let unique: BTreeSet<_> = atoms.iter().copied().collect();
    if unique.is_empty() || unique.len() != atoms.len() {
        return None;
    }
    let mut candidates = values.into_iter().filter_map(|value| {
        let source = value.launch.as_ref()?;
        let ids: Vec<_> = source.atoms.iter().flatten().copied().collect();
        if ids.len() != atoms.len()
            || !atoms.iter().all(|id| ids.contains(id))
            || source.atoms.len() != value.frame.numbers.len()
            || state.is_some_and(|(charge, multiplicity)| {
                value.frame.charge != charge || value.frame.multiplicity != multiplicity
            })
            || value.frame.validate().is_err()
            || science::baseline(document, &ids) != source.baseline
        {
            return None;
        }
        for (index, id) in source.atoms.iter().enumerate() {
            let Some(id) = id else {
                continue;
            };
            let atom = document.atom(*id)?;
            let element =
                reshiki::chemistry::ELEMENTS.get(usize::from(*value.frame.numbers.get(index)?))?;
            if atom.element != element.symbol
                || atom.isotope != u32::from(value.frame.isotopes.get(index).copied().unwrap_or(0))
            {
                return None;
            }
        }
        Some(Launch {
            frame: Arc::clone(&value.frame),
            atoms: source.atoms.clone(),
            baseline: source.baseline.clone(),
        })
    });
    let launch = candidates.next()?;
    candidates.next().is_none().then_some(launch)
}

fn optimized_start<'a>(
    input: &TsInput,
    values: impl IntoIterator<Item = &'a SpeciesValue>,
) -> Option<Launch> {
    optimized_molecule(
        &input.document,
        &input.plan.start_atoms,
        Some((input.charge, input.multiplicity)),
        values,
    )
}

/// Only explicitly drawn reactants supply the atom IDs for a 2→2 step.
fn encounter_reactants(
    input: &TsInput,
    step: &Step,
    minima: &Minima,
) -> Result<Vec<Reactant>, String> {
    if input.plan.start != Side::Reactant {
        return Err("A 2→2 transition-state search must start from the reactants".into());
    }
    let reaction = reshiki::reaction_mapping::reaction(&input.document, step.arrow)
        .map_err(|error| error.to_string())?;
    let molecules: Vec<Vec<u64>> = reaction
        .reactants
        .iter()
        .flat_map(|participant| reactions::molecules(&input.document, &participant.atoms))
        .collect();
    if molecules.len() != 2 {
        return Err("A 2→2 transition-state search requires two reactant molecules".into());
    }
    molecules
        .into_iter()
        .map(|mut atoms| {
            atoms.sort_unstable();
            let term = step.drawn_side(false).iter().find(|term| term.atoms == atoms)
                .ok_or("Can't build the encounter complex: both reactants must be drawn separately in this step")?;
            let value = minima.values.get(&term.species)
                .ok_or("Can't build the encounter complex: a reactant optimization did not complete")?;
            if let Some(launch) = optimized_molecule(&input.document, &atoms, None, [value]) {
                return Ok(Reactant::Optimized((launch.frame, launch.atoms)));
            }
            if let Some(launch) = &value.launch
                && !reshiki::calculation_result::same_drawn_atoms(&launch.atoms, &atoms)
            {
                return Ok(Reactant::Instance {
                    atoms,
                    charge: value.frame.charge,
                    multiplicity: value.frame.multiplicity,
                });
            }
            Err("Can't build the encounter complex: no optimized geometry for this drawing of a reactant".into())
        })
        .collect()
}

#[derive(Default)]
struct Minima {
    values: BTreeMap<usize, SpeciesValue>,
    failures: BTreeMap<usize, SpeciesFailure>,
    warnings: BTreeMap<usize, String>,
}

impl Minima {
    fn stereo_failed(&self, step: &Step) -> bool {
        step.reactants.iter().chain(&step.products).any(|term| {
            matches!(
                self.failures.get(&term.species),
                Some(SpeciesFailure::Stereo(_))
            )
        })
    }
}

fn endpoint_value(
    request: &Request,
    step: &Step,
    options: StepOptions,
    minima: &Minima,
) -> StepValue {
    let mut value = StepValue::empty(step.arrow, request.level);
    value.transition_state_requested =
        options.transition_state() || plan::skipped_barrier(step).is_some();
    let sum = |terms: &[super::super::plan::Term], free| {
        super::super::plan::sum_energy(terms.iter().copied(), |index| {
            species_energy(minima.values.get(&index)?, free)
        })
    };
    let kcal = qcdata::KCAL_PER_HARTREE;
    if options.reaction_energy {
        value.energy = sum(&step.reactants, false)
            .zip(sum(&step.products, false))
            .map(|(r, p)| (p - r) * kcal);
    }
    if options.free_energy {
        value.gibbs = sum(&step.reactants, true)
            .zip(sum(&step.products, true))
            .map(|(r, p)| (p - r) * kcal);
    }
    let mut reasons: Vec<String> = step
        .reactants
        .iter()
        .map(|term| (term, options.frequencies()))
        .chain(step.products.iter().map(|term| (term, options.free_energy)))
        .filter_map(|(term, needs_frequency)| {
            minima
                .failures
                .get(&term.species)
                .map(SpeciesFailure::reason)
                .or_else(|| {
                    needs_frequency
                        .then(|| minima.warnings.get(&term.species).map(String::as_str))
                        .flatten()
                })
                .map(|reason| {
                    format!(
                        "{}: {reason}",
                        request
                            .plan
                            .species
                            .get(term.species)
                            .map_or("Species", |species| species.label.as_str())
                    )
                })
        })
        .collect();
    reasons.sort();
    reasons.dedup();
    if options.reaction_energy && value.energy.is_none() && reasons.is_empty() {
        reasons.push("Reaction energy is unavailable".into());
    }
    if options.free_energy && value.gibbs.is_none() && reasons.is_empty() {
        reasons.push("Reaction free energy is unavailable".into());
    }
    value.error = (!reasons.is_empty()).then(|| reasons.join("; "));
    value
}

fn calculate(
    request: &Request,
    backend: &mut impl Backend,
    cancel: &Cancel,
    mut emit: impl FnMut(EventKind),
) -> Result<(), String> {
    if !matches!(
        request.level.method,
        qcdata::XtbMethod::Gfn2Xtb | qcdata::XtbMethod::GXtb | qcdata::XtbMethod::Mlip
    ) {
        return Err("Scheme calculations require GFN2-xTB, g-xTB, or ML Potential".into());
    }
    if request.options.len() != request.plan.steps.len()
        || request.inputs.len() != request.plan.steps.len()
    {
        return Err("Review every scheme step before calculating".into());
    }
    if request
        .retry
        .is_some_and(|index| index >= request.plan.steps.len())
    {
        return Err("The scheme step to retry is unavailable".into());
    }
    let active: Vec<_> = request
        .plan
        .steps
        .iter()
        .zip(&request.options)
        .zip(&request.inputs)
        .enumerate()
        .filter(|(index, _)| request.retry.is_none_or(|retry| retry == *index))
        .filter(|(_, ((_, options), _))| options.any())
        .map(|(index, ((step, options), input))| (index, step, *options, input))
        .collect();
    let mut needed = BTreeSet::new();
    let mut owners = Vec::new();
    for &(index, step, _, _) in &active {
        for term in step.reactants.iter().chain(&step.products) {
            if needed.insert(term.species) {
                owners.push((term.species, index));
            }
        }
    }
    if let (Some(species), Some(&(index, ..))) =
        (plan::detached_reference(&request.plan), active.first())
        && needed.insert(species)
    {
        owners.push((species, index));
    }
    let frequencies = frequency_species(
        &request.plan,
        &request.options,
        active.iter().map(|(index, _, _, _)| *index),
    );
    let mut minima = Minima::default();
    let mut ready = BTreeSet::new();
    let mut endpoints = BTreeMap::new();
    let mut publish = |minima: &Minima,
                       pending_hessian: Option<usize>,
                       emit: &mut dyn FnMut(EventKind)| {
        for &(index, step, options, _) in &active {
            if ready.contains(&index)
                || !step.reactants.iter().chain(&step.products).all(|term| {
                    minima.values.contains_key(&term.species)
                        || minima.failures.contains_key(&term.species)
                })
            {
                continue;
            }
            let waiting_for_thermo = pending_hessian.is_some_and(|species| {
                (options.frequencies() && step.reactants.iter().any(|t| t.species == species))
                    || (options.free_energy && step.products.iter().any(|t| t.species == species))
            });
            if waiting_for_thermo {
                let electronic = StepOptions {
                    free_energy: false,
                    free_barrier: false,
                    ..options
                };
                let mut value = endpoint_value(request, step, electronic, minima);
                // Suppressing pending thermal quantities must not erase the
                // original request to verify a transition-state connection.
                value.transition_state_requested =
                    options.transition_state() || plan::skipped_barrier(step).is_some();
                if value.energy.is_some() {
                    emit(EventKind::Endpoints { index, value });
                }
                continue;
            }
            let value = endpoint_value(request, step, options, minima);
            if options.transition_state() && !minima.stereo_failed(step) {
                emit(EventKind::Endpoints {
                    index,
                    value: value.clone(),
                });
                endpoints.insert(index, value);
            } else {
                emit(EventKind::Step { index, value });
            }
            ready.insert(index);
        }
    };
    // Every required minimum is ready before a slow TS can hold up another
    // step's ground-state calculation. Each shared species is visited once.
    for &(species_index, index) in &owners {
        checked(cancel)?;
        let Some(species) = request.plan.species.get(species_index) else {
            return Err("The scheme refers to a missing species".into());
        };
        let progress = Progress {
            step: index,
            species: Some(species_index),
            label: format!("Optimizing {}", species.label),
            completed_species: minima.values.len(),
            total_species: needed.len(),
            stage: None,
        };
        emit(EventKind::Progress(progress));
        let expected_mlip = request.mlip.as_ref().map(MlipIdentity::from_open);
        let cached = request
            .cache
            .iter()
            .rev()
            .find(|value| {
                value.key == species.key
                    && value.level == request.level
                    && mlip_identity_matches(
                        request.level,
                        expected_mlip.as_ref(),
                        value.mlip.as_ref(),
                    )
            })
            .map(|value| SpeciesValue {
                species: species_index,
                level: value.level,
                frame: Arc::clone(&value.frame),
                result: Arc::clone(&value.result),
                launch: value.launch.clone(),
            });
        let needs_freq = frequencies.contains(&species_index);
        let computed = if let Some(cached) = cached
            .as_ref()
            .filter(|value| !needs_freq || has_thermo(value))
        {
            Ok(SpeciesComputed {
                value: cached.clone(),
                warning: None,
            })
        } else {
            backend.species(
                SpeciesJob {
                    index: species_index,
                    species,
                    level: request.level,
                    frequencies: needs_freq,
                    cached,
                },
                cancel,
                &mut |value| {
                    emit(EventKind::Species {
                        key: species.key.clone(),
                        value: value.clone(),
                    });
                    minima.values.insert(species_index, value.clone());
                    // A Hessian for this minimum can block other steps that
                    // already have all their electronic energies.
                    publish(&minima, Some(species_index), &mut emit);
                },
            )
        };
        match computed {
            Ok(computed) => {
                emit(EventKind::Species {
                    key: species.key.clone(),
                    value: computed.value.clone(),
                });
                minima.values.insert(species_index, computed.value);
                if let Some(warning) = computed.warning {
                    minima.warnings.insert(species_index, warning);
                }
            }
            Err(reason) => {
                checked(cancel)?;
                minima.failures.insert(species_index, reason);
            }
        }
        publish(&minima, None, &mut emit);
    }
    for &(index, step, options, input) in &active {
        if !options.transition_state() || minima.stereo_failed(step) {
            continue;
        }
        checked(cancel)?;
        let mut progress = Progress {
            step: index,
            species: None,
            label: "Preparing step".into(),
            completed_species: minima.values.len(),
            total_species: needed.len(),
            stage: None,
        };
        emit(EventKind::Progress(progress.clone()));
        let Some(mut value) = endpoints.remove(&index) else {
            return Err("The scheme step has no endpoint results".into());
        };
        let sum = |terms: &[super::super::plan::Term], free| {
            super::super::plan::sum_energy(terms.iter().copied(), |index| {
                species_energy(minima.values.get(&index)?, free)
            })
        };
        let reactant = sum(&step.reactants, false);
        let reactant_g = options
            .frequencies()
            .then(|| sum(&step.reactants, true))
            .flatten();
        let kcal = qcdata::KCAL_PER_HARTREE;
        let mut reasons: Vec<_> = value.error.take().into_iter().collect();
        match input {
            Err(reason) => reasons.push(reason.clone()),
            Ok(None) => {
                reasons.push("Review the atom map before searching for a transition state".into())
            }
            Ok(Some(input)) => {
                let encounter = input.plan.shape == (2, 2);
                progress.species = None;
                progress.label = if encounter {
                    "Building encounter complex".into()
                } else {
                    "Finding a transition state".into()
                };
                progress.stage = Some(Stage::Endpoints);
                emit(EventKind::Progress(progress.clone()));
                let start = if encounter {
                    TransitionStart::Encounter(encounter_reactants(input, step, &minima))
                } else {
                    TransitionStart::Single(optimized_start(input, minima.values.values()))
                };
                let result = backend.transition(
                    TransitionJob {
                        drawings: request.drawings.clone(),
                        input,
                        start,
                        arrow: step.arrow,
                        level: request.level,
                        free: options.free_barrier,
                    },
                    cancel,
                    &mut |event| {
                        match event {
                            job::Progress::Stage(stage) => {
                                progress.stage = Some(stage);
                                progress.label = match stage {
                                    Stage::Endpoints => "Building both ends",
                                    Stage::Idpp | Stage::Neb => "Finding a path",
                                    Stage::Saddle => "Refining the transition state",
                                    Stage::Irc => "Checking where it leads",
                                    Stage::Thermochemistry => "Calculating frequencies",
                                }
                                .into();
                            }
                            job::Progress::Neb { iteration, .. } => {
                                progress.label = format!("Finding a path · iteration {iteration}")
                            }
                            job::Progress::Discovery(label) => progress.label = label,
                            job::Progress::ScfRetry(temperature) => {
                                progress.label = format!("SCF retried at {temperature} K")
                            }
                            job::Progress::Saddle { step } => {
                                progress.label =
                                    format!("Refining the transition state · step {step}")
                            }
                            _ => return,
                        }
                        emit(EventKind::Progress(progress.clone()));
                    },
                );
                match result {
                    Ok(ts) => {
                        if let Some(discovered) = &ts.discovered {
                            if !discovered.gaps.is_empty() {
                                reasons.push(format!(
                                    "Discovered path has {} unresolved gap{}",
                                    discovered.gaps.len(),
                                    if discovered.gaps.len() == 1 { "" } else { "s" },
                                ));
                            }
                            if options.free_barrier
                                && (discovered.order.iter().any(|&id| {
                                    id > 1
                                        && discovered.minima.get(id).is_none_or(|minimum| {
                                            minimum.gibbs_correction_hartree.is_none()
                                        })
                                }) || discovered
                                    .segments
                                    .iter()
                                    .any(|segment| segment.ts.thermo.is_none()))
                            {
                                reasons.push(
                                    "Some discovered elementary-step free energies are unavailable"
                                        .into(),
                                );
                            }
                        } else if ts.result.status == qcdata::Status::Converged {
                            if options.barrier {
                                value.barrier = reactant
                                    .zip(ts.result.energy_hartree)
                                    .map(|(r, t)| (t - r) * kcal)
                                    .filter(|b| b.is_finite());
                                if value.barrier.is_none() && reasons.is_empty() {
                                    reasons.push("Transition-state barrier is unavailable".into());
                                }
                            }
                            if options.free_barrier {
                                value.free_barrier = reactant_g
                                    .zip(ts.result.energy_hartree.zip(ts.result.thermo.as_ref()))
                                    .map(|(r, (t, g))| (t + g.gibbs_correction_hartree - r) * kcal)
                                    .filter(|g| g.is_finite());
                                if value.free_barrier.is_none() {
                                    reasons
                                        .push("Transition-state free energy is unavailable".into());
                                }
                            }
                        } else {
                            let reason = match &ts.result.status {
                                qcdata::Status::NotConverged { reason }
                                | qcdata::Status::Failed { reason } => reason.as_str(),
                                _ => "No reliable transition state found",
                            };
                            reasons.push(reason.into());
                        }
                        value.ts = Some(ts.result);
                        value.discovered = ts.discovered;
                        value.frames = ts.frames;
                        value.launch = Some(ts.launch);
                    }
                    Err(reason) => reasons.push(reason),
                }
            }
        }
        value.error = (!reasons.is_empty()).then(|| reasons.join("; "));
        emit(EventKind::Step { index, value });
        checked(cancel)?;
    }
    checked(cancel)
}

struct Native {
    executable: PathBuf,
    threads: u32,
    mlip: Option<reshiki_xtb_worker::protocol::MlipOpen>,
}

impl Native {
    fn launch(
        &self,
        document: &Document,
        atoms: &[u64],
        charge: i32,
        multiplicity: u32,
        cancel: &Cancel,
    ) -> Result<Launch, String> {
        checked(cancel)?;
        let atom = *atoms.first().ok_or("The calculation has no atoms")?;
        if let Ok(mut launch) = science::launch(document, atom, charge, multiplicity) {
            launch.frame = Arc::new(with_masses(&launch.frame));
            return Ok(launch);
        }
        let mut doc = document.clone();
        let prepared = Prepared::starting(&doc, atoms, Mode::Strict)
            .or_else(|_| Prepared::starting(&doc, atoms, Mode::Relaxed))
            .map_err(|error| error.to_string())?;
        let client = Client::new(self.executable.clone(), Default::default())
            .map_err(|error| error.to_string())?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        let field = if prepared.mmff_available() {
            ForceField::Mmff94s
        } else {
            ForceField::Uff
        };
        let generated = runtime.block_on(async {
            tokio::select! {
                result = client.generate(&prepared, field) => result.map_err(|error| error.to_string()),
                _ = async { while !cancel.is_cancelled() { tokio::time::sleep(Duration::from_millis(20)).await; } } => Err("Scheme calculation canceled".into()),
            }
        })?;
        checked(cancel)?;
        let model = prepared
            .model(&generated)
            .map_err(|error| error.to_string())?;
        doc.models
            .retain(|old| !old.linked_atoms.iter().any(|id| atoms.contains(id)));
        doc.models.push(model);
        let mut launch =
            science::launch(&doc, atom, charge, multiplicity).map_err(|error| error.to_string())?;
        launch.frame = Arc::new(with_masses(&launch.frame));
        Ok(launch)
    }

    fn ordinary(
        &self,
        input: &Frame,
        level: Level,
        optimize: bool,
        frequencies: bool,
        cancel: &Cancel,
    ) -> Result<(Arc<Frame>, Arc<CalcResult>), String> {
        checked(cancel)?;
        let config = state::Config {
            task: if optimize {
                CalcTask::Optimize
            } else {
                CalcTask::Frequencies
            },
            method: level.method,
            charge: input.charge,
            unpaired: input
                .multiplicity
                .checked_sub(1)
                .ok_or("Multiplicity must be positive")?,
            solvent: level.solvent(),
            xtb68: false,
            accuracy: None,
            temperature_k: None,
            max_iterations: None,
            threads: self.threads.max(1),
            tight: true,
            fixed: Vec::new(),
            mlip_model: None,
            mlip_electronic: reshiki::calculation_result::MlipElectronicOverride::FollowPreference,
        };
        let mut job = reshiki::calculation_result::job_for_frame(&config, input, Vec::new());
        job.mlip = (level.method == qcdata::XtbMethod::Mlip)
            .then(|| self.mlip.clone())
            .flatten();
        job.frequencies = frequencies;
        let started = Instant::now();
        let report = driver::run(&self.executable, job, cancel, |_| {})
            .map_err(|error| error.to_string())?;
        checked(cancel)?;
        if report.computed.method.xtb_method() != level.method {
            return Err("The worker returned a different electronic method".into());
        }
        if !report.converged {
            return Err(format!(
                "Species optimization did not converge after {} steps",
                report.steps
            ));
        }
        let frame = Arc::new(Frame {
            positions_angstrom: report.positions.clone(),
            ..input.clone()
        });
        let mut result = report
            .computed
            .to_calc_result(
                &frame,
                if optimize {
                    qcdata::Task::Optimize
                } else {
                    qcdata::Task::Hessian
                },
                &report.engine,
                None,
            )
            .map_err(|error| error.to_string())?;
        result.input_frame = Some(input.hash());
        if let qcdata::Settings::Xtb(settings) = &mut result.settings {
            settings.threads = Some(config.threads);
            settings.convergence = Some(qcdata::Convergence::Tight);
        }
        result.status = qcdata::Status::Converged;
        result.run = Some(qcdata::RunSummary {
            seconds: started.elapsed().as_secs_f64(),
            scf_iterations: report
                .evaluations
                .iter()
                .map(|value| value.scf_iterations as u32)
                .collect(),
            finished: Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
            search: None,
            transition_state: None,
        });
        if optimize {
            result.provenance.method = Some(driver::optimizer_provenance(
                result.provenance.method.as_deref().unwrap_or("xTB"),
                &report.optimizers,
            ));
        }
        result.validate(&frame).map_err(|error| error.to_string())?;
        Ok((frame, Arc::new(result)))
    }

    fn compute_species(
        &self,
        job: SpeciesJob<'_>,
        cancel: &Cancel,
        minimum: &mut dyn FnMut(&SpeciesValue),
        optimize: impl FnOnce(&Frame) -> Result<(Arc<Frame>, Arc<CalcResult>), String>,
    ) -> Result<SpeciesComputed, SpeciesFailure> {
        let SpeciesJob {
            index,
            species,
            level,
            frequencies,
            cached,
        } = job;
        let mut value = if let Some(cached) = cached {
            cached
        } else {
            let atoms: Vec<_> = species
                .calculation
                .atoms
                .iter()
                .map(|atom| atom.id)
                .collect();
            let launch = self.launch(
                &species.calculation,
                &atoms,
                species.charge,
                species.multiplicity,
                cancel,
            )?;
            let (frame, result) = optimize(&launch.frame)?;
            check_species_stereo(&species.calculation, &launch.atoms, &frame)
                .map_err(SpeciesFailure::Stereo)?;
            SpeciesValue {
                species: index,
                level,
                frame,
                result,
                launch: Some(launch),
            }
        };
        let mut warning = None;
        if frequencies && !has_thermo(&value) {
            minimum(&value);
            match self.ordinary(&value.frame, level, false, true, cancel) {
                Ok((_, result)) => {
                    let mut combined = (*result).clone();
                    // Frequencies analyze the exact cached minimum. Retain the
                    // optimization's energy and provenance as the shared input.
                    combined.task = qcdata::Task::Optimize;
                    combined.energy_hartree = value.result.energy_hartree;
                    combined.provenance = value.result.provenance.clone();
                    combined.input_frame = value.result.input_frame;
                    value.result = Arc::new(combined);
                    if !has_thermo(&value) {
                        let mut electronic = (*value.result).clone();
                        electronic.thermo = None;
                        value.result = Arc::new(electronic);
                        warning = Some("Free energy unavailable: the frequency check did not confirm a minimum".into());
                    }
                }
                Err(reason) => {
                    checked(cancel)?;
                    warning = Some(format!("Free energy unavailable: {reason}"));
                }
            }
        }
        Ok(SpeciesComputed { value, warning })
    }

    fn transition_start(
        &self,
        input: &TsInput,
        start: TransitionStart,
        level: Level,
        free: bool,
        cancel: &Cancel,
    ) -> Result<(Launch, Vec<[usize; 3]>), String> {
        checked(cancel)?;
        match start {
            TransitionStart::Single(optimized) => {
                let launch = match optimized {
                    Some(launch) => launch,
                    None => self.launch(
                        &input.document,
                        &input.plan.start_atoms,
                        input.charge,
                        input.multiplicity,
                        cancel,
                    )?,
                };
                Ok((launch, Vec::new()))
            }
            TransitionStart::Encounter(reactants) => {
                let unpaired = input
                    .multiplicity
                    .checked_sub(1)
                    .ok_or("Multiplicity must be positive")?;
                let state = (input.charge, unpaired);
                let (start, placed_hydrogens) = encounter_start(
                    &input.document,
                    &input.plan,
                    level.effective(),
                    free,
                    state,
                    || {
                        reactants?
                            .into_iter()
                            .map(|reactant| match reactant {
                                Reactant::Optimized(frame) => Ok(frame),
                                Reactant::Instance {
                                    atoms,
                                    charge,
                                    multiplicity,
                                } => {
                                    let drawing = reshiki::xtb_data::species::calculation(
                                        &input.document,
                                        &atoms,
                                    );
                                    let launch = self.launch(
                                        &drawing,
                                        &atoms,
                                        charge,
                                        multiplicity,
                                        cancel,
                                    )?;
                                    let (frame, _) =
                                        self.ordinary(&launch.frame, level, true, false, cancel)?;
                                    check_species_stereo(&drawing, &launch.atoms, &frame)?;
                                    Ok((frame, launch.atoms))
                                }
                            })
                            .collect()
                    },
                )?;
                Ok((start.launch, placed_hydrogens))
            }
        }
    }
}

fn with_masses(frame: &Frame) -> Frame {
    let mut frame = frame.clone();
    if frame.masses_amu.is_empty() {
        frame.masses_amu = science::isotope_masses(&frame).unwrap_or_default();
    }
    frame
}

impl Backend for Native {
    fn species(
        &mut self,
        job: SpeciesJob<'_>,
        cancel: &Cancel,
        minimum: &mut dyn FnMut(&SpeciesValue),
    ) -> Result<SpeciesComputed, SpeciesFailure> {
        let level = job.level;
        self.compute_species(job, cancel, minimum, |frame| {
            self.ordinary(frame, level, true, false, cancel)
        })
    }

    fn transition(
        &mut self,
        job: TransitionJob<'_>,
        cancel: &Cancel,
        progress: &mut dyn FnMut(job::Progress),
    ) -> Result<TransitionComputed, String> {
        let TransitionJob {
            drawings,
            input,
            start,
            arrow,
            level,
            free,
        } = job;
        let (launch, placed_hydrogens) =
            self.transition_start(input, start, level, free, cancel)?;
        let mut bonds = transition::card::BondChanges::from_plan(&input.document, &input.plan);
        bonds.0.automatic = input.automatic;
        let reaction = reshiki::reaction_mapping::reaction(&input.document, arrow)
            .map_err(|error| error.to_string())?;
        let context = arrow_data::context(
            &input.document,
            reaction,
            &input.plan,
            "Reaction scheme step".into(),
            Some("Reactant"),
        );
        let request = transition::Request {
            drawings,
            endpoint_fallback: None,
            method: level.method,
            solvent: level.solvent(),
            arrow,
            free_energy: free,
            bonds,
            display_title: None,
            context,
            plan: input.plan.clone(),
            images: input.images,
            mlip: (level.method == qcdata::XtbMethod::Mlip)
                .then(|| self.mlip.clone())
                .flatten(),
            placed_hydrogens,
            retry: None,
        };
        let drawn = drawn_bonds(&input.document, &input.plan);
        let stream = job::start_scheme(
            launch.clone(),
            request.clone(),
            drawn,
            job::SearchPath::New(input.images),
            cancel.clone(),
        );
        iced::futures::executor::block_on(async {
            let mut stream = Box::pin(stream);
            while let Some(event) = stream.next().await {
                match event {
                    job::Event::Done(result) => {
                        let report = result.map_err(|failure| failure.to_string())?;
                        let finished = finish_scheme_report(
                            Arc::unwrap_or_clone(report),
                            request.report_metadata(),
                        );
                        return Ok(TransitionComputed {
                            result: Arc::new(finished.result),
                            frames: finished.frames.into_iter().map(Arc::new).collect(),
                            launch,
                            discovered: finished.discovered,
                        });
                    }
                    job::Event::Progress(event) => progress(event),
                }
            }
            Err("The transition-state worker ended before returning a result".into())
        })
    }
}

#[cfg(test)]
mod tests;
