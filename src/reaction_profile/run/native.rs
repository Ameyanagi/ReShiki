//! Blocking entry point for CLI and agent hosts. The executable must run
//! ReShiki's geometry and xTB worker modes.
use super::{Plan, Report, all_drawn, path, review_document, side_energy, store};
use crate::{
    calculation_model::{
        self, CalculationModel, Start,
        stages::{self, Decision},
    },
    calculation_result::{self, CalcTask, same_drawn_atoms},
    document::Document,
    graphics::EnergyUnit,
    qcdata::{self, KCAL_PER_HARTREE, XtbMethod},
    reaction_energy::{self, ReactantFrame},
    reaction_profile::plan::{Species, Step},
    reactions::{self, review, ts_plan::TsPlan},
    science::{self, Launch},
    ts_search::{self, Drawings, SearchPath, ThermoScope, encounter, launch},
    xtb_data::{Level, arrow},
};
use reshiki_xtb_worker::client::Cancel;
use std::{ops::ControlFlow, sync::Arc, time::Instant};

#[derive(Clone, Debug)]
pub struct Options {
    /// An empty list selects all eligible reaction arrows.
    pub arrows: Vec<u64>,
    pub level: Level,
    pub unit: EnergyUnit,
    pub barriers: bool,
    pub free_energy: bool,
    pub accept_proposed: bool,
    pub images: usize,
    pub threads: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            arrows: Vec::new(),
            level: Level::gas(XtbMethod::Gfn2Xtb),
            unit: EnergyUnit::default(),
            barriers: true,
            free_energy: false,
            accept_proposed: false,
            images: 15,
            threads: 1,
        }
    }
}

impl Options {
    pub fn from_document(doc: &Document) -> Self {
        let mut options = Self::default();
        if let Some(level) = &doc.calc_level {
            options.level = Level::from_doc(level);
        }
        options
    }
}

pub struct Output {
    pub document: Document,
    pub summary: serde_json::Value,
    pub complete: bool,
}

fn check_cancel(cancel: &Cancel) -> Result<(), String> {
    if cancel.is_cancelled() {
        return Err("Scheme calculation canceled".into());
    }
    Ok(())
}

fn selected_plan(doc: &Document, selected: &[u64], accept_proposed: bool) -> Result<Plan, String> {
    let mut arrows = Vec::new();
    let all = doc
        .arrows
        .iter()
        .filter(|a| arrow::is_reaction_arrow(doc, a.id))
        .map(|a| a.id);
    for id in all
        .filter(|_| selected.is_empty())
        .chain(selected.iter().copied())
    {
        let reaction =
            arrow::scheme_preview(doc, id).map_err(|reason| format!("Arrow {id}: {reason}"))?;
        if !accept_proposed && review::species::has_drawn_transition_state(doc, &reaction) {
            return Err(format!(
                "Arrow {id}: review the endpoint marked as a transition state before accepting it as a ground-state molecule"
            ));
        }
        if !arrows.contains(&reaction.arrow) {
            arrows.push(reaction.arrow);
        }
    }
    match arrows.as_slice() {
        [] => Err("The drawing has no reaction arrows".into()),
        [arrow] => Plan::balanced_single(doc, *arrow),
        _ => Plan::read(doc, &arrows),
    }
}

/// Compute a complete set of separated minima before any barrier. A failed
/// search leaves a usable profile and a per-step reason for the missing saddle.
pub fn calculate_scheme(
    doc: &Document,
    options: &Options,
    cancel: &Cancel,
    mut progress: impl FnMut(String),
) -> Result<Output, String> {
    check_cancel(cancel)?;
    let level = options.level;
    if level.method == XtbMethod::Mlip {
        return Err("Select an xTB method for headless scheme calculations".into());
    }
    if level != level.effective() {
        return Err(format!("{} does not support solvent", level.method.label()));
    }
    if options.barriers {
        review::path_images(&options.images.to_string())?;
        if !level.method.capabilities().transition_state {
            return Err("Transition-state searches need GFN2-xTB or g-xTB".into());
        }
    }
    let mut plan = selected_plan(doc, &options.arrows, options.accept_proposed)?;
    let mut output = doc.clone();
    output.calc_level = Some(level.to_doc());
    let mut report = Report::default();
    for (index, species) in plan.species.iter().enumerate() {
        check_cancel(cancel)?;
        progress(format!(
            "Species {}/{} · {}",
            index + 1,
            plan.species.len(),
            species.label
        ));
        let value = minimum(doc, species, index, options, cancel, |reason| {
            plan.notes.push(format!(
                "{}: frequencies unavailable. {reason}",
                species.label
            ));
        })
        .map_err(|reason| format!("{}: {reason}", species.label))?;
        report.species.push(value);
    }
    let drawings = options.barriers.then(|| Drawings::new(doc));
    for (index, step) in plan.steps.iter().enumerate() {
        check_cancel(cancel)?;
        progress(format!(
            "Step {}/{} · arrow {}",
            index + 1,
            plan.steps.len(),
            step.arrow
        ));
        let mut value = path::StepValue::empty(step.arrow, level);
        let delta = |free| {
            let left = side_energy(&report, &step.reactants, free)?;
            let right = side_energy(&report, &step.products, free)?;
            Some((right - left) * KCAL_PER_HARTREE)
        };
        value.energy = delta(false);
        if options.free_energy {
            value.gibbs = delta(true);
        }
        if let Some(drawings) = &drawings {
            value.transition_state_requested = true;
            let searched =
                review_step(doc, &plan, index, step, options).and_then(|(source, reviewed)| {
                    let search = reviewed.search.ok_or_else(|| {
                        reviewed.barrier_refusal.map_or_else(
                            || "No transition-state plan".into(),
                            |reason| reason.to_string(),
                        )
                    })?;
                    let mut frozen = launch::prepare(
                        &source,
                        step.arrow,
                        search.plan,
                        launch::Options {
                            level,
                            images: search.images,
                            free_energy: options.free_energy,
                            endpoint_fallback: None,
                            automatic: reviewed.automatic,
                            charge: search.charge,
                            unpaired: search.unpaired,
                        },
                        |_| None,
                    )?;
                    frozen.search.drawings = drawings.clone();
                    let start = search_start(
                        &source,
                        &mut frozen,
                        &reviewed.species,
                        &report,
                        options.threads,
                        cancel,
                    )?;
                    let finished = ts_search::run(
                        &start,
                        &frozen.search,
                        &launch::drawn_bonds(&source, &frozen.search.plan),
                        SearchPath::New(frozen.search.images),
                        cancel,
                        |_| ControlFlow::Continue(()),
                        ThermoScope::SaddleOnly,
                    )
                    .map_err(|e| e.to_string())?;
                    let finished = ts_search::finish_scheme_report(
                        finished,
                        ts_search::ReportMetadata {
                            method: level.method,
                            arrow: step.arrow,
                            refined_from: None,
                            free_energy: options.free_energy,
                            mapping: &frozen.mapping,
                            context: &frozen.context,
                        },
                    );
                    // A single original arrow may accept roles and maps as in ts --rsk.
                    // Never copy temporary balancing atoms into the document.
                    if plan.steps.len() == 1 && original_review(doc, step)? {
                        output = source;
                        output.calc_level = Some(level.to_doc());
                    }
                    value.ts = Some(Arc::new(finished.result));
                    value.frames = finished.frames.into_iter().map(Arc::new).collect();
                    value.launch = Some(start);
                    value.discovered = finished.discovered;
                    resolve_barrier(step, &report, &mut value, options.free_energy)
                });
            value.error = searched.err();
        }
        if options.free_energy && value.gibbs.is_none() {
            value
                .error
                .get_or_insert_with(|| "Endpoint free energy is unavailable".into());
        }
        if let Some(reason) = &value.error {
            progress(format!("Step {} · {reason}", index + 1));
        }
        report.steps.push(Some(value));
    }
    check_cancel(cancel)?;
    let (failures, profile_only) = store(&mut output, &plan, &report);
    if !failures.is_empty() {
        return Err(format!(
            "Could not save calculation results. {}",
            failures.join(" · ")
        ));
    }
    for index in profile_only {
        if let Some(step) = plan.steps.get_mut(index) {
            step.notes.push(
                "The transition-state search is shown only in the profile. Its calculation used endpoint roles, atoms or maps that the drawing does not record.".into(),
            );
        }
    }
    super::output::finish(
        doc,
        output,
        &plan,
        &report,
        options.unit,
        options.free_energy,
    )
}

fn minimum(
    doc: &Document,
    species: &Species,
    index: usize,
    options: &Options,
    cancel: &Cancel,
    note: impl FnOnce(String),
) -> Result<path::SpeciesValue, String> {
    let level = options.level;
    for atoms in &species.instances {
        if let Some((frame, result, launch)) = reaction_energy::scheme_reusable(
            doc,
            atoms,
            species.charge,
            species.multiplicity,
            level,
            options.free_energy,
        ) && science::stereo_changes(doc, &launch.atoms, &frame)
            .is_ok_and(|changes| changes.is_empty())
        {
            return Ok(path::SpeciesValue {
                species: index,
                level,
                frame,
                result,
                launch: Some(launch),
            });
        }
    }
    let drawing = &species.calculation;
    let input = review::Species {
        atoms: drawing.atoms.iter().map(|atom| atom.id).collect(),
        charge: species.charge,
        multiplicity: species.multiplicity,
        coefficient: 1,
        product: false,
    };
    let task = if options.free_energy {
        CalcTask::OptFreq
    } else {
        CalcTask::Optimize
    };
    let (launch, frame, result) =
        optimize(drawing, &input, task, level, options.threads, cancel, note)?;
    Ok(path::SpeciesValue {
        species: index,
        level,
        frame: Arc::new(frame),
        result: Arc::new(result),
        launch: (!species.atoms.is_empty()).then_some(launch),
    })
}

fn optimize(
    drawing: &Document,
    input: &review::Species,
    task: CalcTask,
    level: Level,
    threads: u32,
    cancel: &Cancel,
    note: impl FnOnce(String),
) -> Result<(Launch, qcdata::Frame, qcdata::CalcResult), String> {
    let mut config = reaction_energy::job_config(input, task, level, threads.max(1));
    config.tight = true;
    let mut launch = calculation_model::start(
        drawing,
        &input.atoms,
        input.charge,
        Some(config.unpaired),
        config.threads,
        cancel,
        |_| {},
    )
    .map_err(|error| error.to_string())?
    .launch;
    let oversized =
        task.frequencies() && launch.frame.numbers.len() > CalcTask::Frequencies.limit();
    if oversized {
        config.task = CalcTask::Optimize;
    }
    if launch.frame.numbers.len() > config.task.limit() {
        return Err(format!(
            "{} accepts up to {} atoms",
            config.task.label(),
            config.task.limit()
        ));
    }
    let job = calculation_result::job(&config, &mut launch);
    let started = Instant::now();
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let (report, frequency_error) =
        reshiki_xtb_jobs::run::run_minimum(&exe, job, cancel).map_err(|e| e.to_string())?;
    check_cancel(cancel)?;
    if oversized {
        note(format!(
            "The frequency limit is {} atoms.",
            CalcTask::Frequencies.limit()
        ));
    } else if let Some(reason) = frequency_error {
        note(reason);
    }
    if !report.converged {
        return Err(format!(
            "Optimization did not converge after {} steps",
            report.steps
        ));
    }
    let converted = calculation_result::from_report(&config, &launch, &report, || {
        calculation_result::ReportMetadata {
            seconds: started.elapsed().as_secs_f64(),
            finished: Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
            keep_full: false,
        }
    })
    .map_err(|error| error.to_string())?;
    let frame = converted
        .frames
        .into_iter()
        .next()
        .ok_or("Optimization returned no geometry")?;
    let changes =
        science::stereo_changes(drawing, &launch.atoms, &frame).map_err(|e| e.to_string())?;
    if !changes.is_empty() {
        let count = changes.len();
        return Err(format!(
            "Optimization changed stereochemistry at {count} site{}",
            if count == 1 { "" } else { "s" }
        ));
    }
    Ok((launch, frame, converted.result))
}

fn original_review(doc: &Document, step: &Step) -> Result<bool, String> {
    let reaction = arrow::scheme_preview(doc, step.arrow)?;
    Ok(!arrow::arrow_has_resting_state(doc, step.arrow)
        && (all_drawn(step) || review::balanced_hydrogen(doc, &reaction) == Some(1))
        && reactions::preview(doc, step.arrow)? == reaction)
}

fn review_step(
    doc: &Document,
    plan: &Plan,
    index: usize,
    step: &Step,
    options: &Options,
) -> Result<(Document, review::ReviewedArrow), String> {
    let detached;
    let source = if plan.steps.len() == 1 && original_review(doc, step)? {
        doc
    } else {
        detached = review_document(plan, index, doc)?;
        &detached
    };
    let candidate = review::review(
        source,
        step.arrow,
        review::Choices {
            card: review::Card {
                free_energy: options.free_energy,
                ..Default::default()
            },
            path_points: Some(options.images.to_string()),
            ..Default::default()
        },
    );
    if let review::Review::Arrow(arrow) = &candidate {
        let reviewed = arrow.run()?;
        if reviewed.search.is_some() && arrow.mapping_uncertain() && !options.accept_proposed {
            return Err(
                "The proposed atom map is ambiguous. Review the mapping or accept the proposal."
                    .into(),
            );
        }
    }
    review::accept(candidate)
}

fn search_start(
    doc: &Document,
    frozen: &mut launch::Frozen,
    species: &[review::Species],
    report: &Report,
    threads: u32,
    cancel: &Cancel,
) -> Result<Launch, String> {
    let request = &mut frozen.search;
    let plan = &request.plan;
    let state = (frozen.charge, frozen.unpaired);
    // Equivalent drawings can share energies. Their optimization frame is
    // usable as a launch only with the exact drawing atom correspondence.
    let optimized = |atoms: &[u64]| {
        report.species.iter().find_map(|value| {
            let launch = value.launch.as_ref()?;
            let ids: Vec<_> = launch.atoms.iter().flatten().copied().collect();
            (same_drawn_atoms(&launch.atoms, atoms)
                && science::baseline(doc, &ids) == launch.baseline)
                .then(|| Launch {
                    frame: Arc::clone(&value.frame),
                    ..launch.clone()
                })
        })
    };
    if plan.shape == (2, 2) {
        let (start, hydrogens) =
            encounter_with(doc, plan, request.level, request.free_energy, state, || {
                species
                    .iter()
                    .filter(|s| !s.product)
                    .map(|input| {
                        if let Some(launch) = optimized(&input.atoms) {
                            return Ok((launch.frame, launch.atoms));
                        }
                        // Equivalent species can have different atom orders or explicit H.
                        // Place this instance (including a balancing copy) in its own order.
                        let drawing = crate::xtb_data::species::calculation(doc, &input.atoms);
                        let (launch, frame, _) = optimize(
                            &drawing,
                            input,
                            CalcTask::Optimize,
                            request.level,
                            threads,
                            cancel,
                            |_| {},
                        )?;
                        Ok((Arc::new(frame), launch.atoms))
                    })
                    .collect()
            })?;
        request.placed_hydrogens = hydrogens;
        return Ok(start.launch);
    }
    if let Some(launch) = optimized(&plan.start_atoms)
        && launch.frame.charge == state.0
        && launch.frame.multiplicity == state.1 + 1
    {
        return Ok(launch);
    }
    calculation_model::start(
        doc,
        &plan.start_atoms,
        state.0,
        Some(state.1),
        threads.max(1),
        cancel,
        |_| {},
    )
    .map(|start| start.launch)
    .map_err(|error| error.to_string())
}

/// Place two optimized reactants for a 2→2 search or use the saved complex
/// when its chemistry, level and bond changes still fit. State is (charge, unpaired).
pub fn encounter_start(
    doc: &Document,
    plan: &TsPlan,
    level: Level,
    free_energy: bool,
    state: (i32, u32),
    reactants: &[ReactantFrame],
) -> Result<(Start, Vec<[usize; 3]>), String> {
    encounter_with(doc, plan, level, free_energy, state, || {
        Ok(reactants.to_vec())
    })
}

fn encounter_with(
    doc: &Document,
    plan: &TsPlan,
    level: Level,
    free_energy: bool,
    state: (i32, u32),
    reactants: impl FnOnce() -> Result<Vec<ReactantFrame>, String>,
) -> Result<(Start, Vec<[usize; 3]>), String> {
    let atoms = &plan.start_atoms;
    let fits = |model: &crate::models3d::Model3d, frame: &qcdata::Frame| {
        encounter::fits(model, plan, level, free_energy, frame)
    };
    let launch = |staged| match stages::decide(doc, atoms, state.0, state.1, true, staged, false) {
        Ok(Decision::Ready(launch)) => Some(launch),
        _ => None,
    };
    let (launch, staged) = match launch(None)
        .filter(|launch| encounter::reuses_complex(doc, atoms, launch, fits))
    {
        Some(launch) => (launch, None),
        None => {
            let model = encounter::model(doc, &reactants()?, plan, level, free_energy)
                .map_err(|error| format!("Can't build the encounter complex: {error}"))?;
            let staged = CalculationModel::new(doc, model, None);
            let launch = launch(Some(&staged)).ok_or("Can't start from the encounter complex")?;
            (launch, Some(staged))
        }
    };
    let models = staged.iter().map(CalculationModel::model).chain(
        doc.models
            .iter()
            .filter(|model| atoms.first().is_some_and(|&atom| model.contains(atom))),
    );
    let hydrogens = encounter::placed_hydrogens(models, &launch.frame, fits);
    let notes = stages::build_notes(doc, &launch, staged.as_ref()).to_vec();
    Ok((
        Start {
            launch,
            staged,
            notes,
        },
        hydrogens,
    ))
}

fn resolve_barrier(
    step: &Step,
    report: &Report,
    value: &mut path::StepValue,
    free: bool,
) -> Result<(), String> {
    if let Some(discovered) = &value.discovered {
        if !discovered.gaps.is_empty() {
            let count = discovered.gaps.len();
            return Err(format!(
                "Discovered path has {count} unresolved gap{}",
                if count == 1 { "" } else { "s" }
            ));
        }
        if free && !discovered.has_gibbs() {
            return Err("Some discovered elementary-step free energies are unavailable".into());
        }
        return Ok(());
    }
    let ts = value.ts.as_ref().ok_or("No transition state")?;
    if ts.status != qcdata::Status::Converged {
        return Err(ts_search::assess_result(ts, None)
            .fallback_reason
            .unwrap_or_else(|| "No reliable transition state".into()));
    }
    let zero = side_energy(report, &step.reactants, false).ok_or("Missing reactant energy")?;
    let gibbs = free
        .then(|| side_energy(report, &step.reactants, true))
        .flatten();
    let (barrier, free_barrier) =
        reaction_energy::separated_barrier(ts, (zero, gibbs)).ok_or("Missing saddle energy")?;
    value.barrier = Some(barrier);
    value.free_barrier = free_barrier;
    if free && free_barrier.is_none() {
        return Err("Missing reactant or saddle free energy".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
