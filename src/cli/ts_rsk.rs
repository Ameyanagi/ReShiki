//! Run a drawing's reaction using the desktop calculation and storage pipeline.
use super::{ERROR_PREFIX, WARNING_PREFIX, args::TsRsk, host::CliError, io};
use crate::{
    calculation_model::{
        self, CalculationModel, Start,
        stages::{self, Decision},
    },
    calculation_result::{self, CalcTask, StoreDecision, StoreInput},
    document::{Document, History, View},
    graphics::EnergyUnit,
    models3d::Model3d,
    naming,
    qcdata::{CalcResult, Frame, XtbMethod},
    reaction_energy::{self, Batch, EndpointResult, StartError, Step, StopReason},
    reaction_profile::{self as profile, path},
    reactions::{
        self, Reaction,
        review::{self, Choices, Review, ReviewedArrow, species},
    },
    science::Freshness,
    transaction,
    ts_search::{self, DiscoveredPath, SearchPath, ThermoScope, encounter, launch, orbitals},
    xtb_data::{
        Level, arrow,
        species::Species,
        ts::{assess_result, saved_search},
    },
};
use reshiki_xtb_jobs::Failure;
use reshiki_xtb_worker::client::Cancel;
use std::{collections::HashMap, io::Write, ops::ControlFlow, sync::Arc, time::Instant};

pub(super) async fn run(
    command: TsRsk,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<bool, CliError> {
    let unit = command.unit;
    let output = command.output.clone();
    let (sender, mut diagnostics) = tokio::sync::mpsc::unbounded_channel();
    let work = crate::task::spawn_blocking(move || {
        calculate(&command, &mut |message| {
            let _ = sender.send(message);
        })
    });
    while let Some(message) = diagnostics.recv().await {
        let _ = writeln!(err, "{message}");
    }
    let (arrow, level, summary) = work
        .await
        .map_err(|error| CliError::Failed(error.to_string()))??;
    let mut lines = vec![format!(
        "Arrow {arrow} · {} · {}",
        level.label(),
        summary.verdict
    )];
    // The references the desktop card names beside each energy.
    for (label, energy, reference) in [
        ("Barrier", summary.barrier, summary.barrier_reference),
        ("Reaction energy", summary.energy, summary.energy_reference),
    ] {
        if let Some(energy) = energy {
            let reference = reference.map_or_else(String::new, |r| format!(" · {r}"));
            lines.push(format!("{label} · {}{reference}", unit.format(energy)));
        }
    }
    let saved = match summary.results {
        0 if summary.refreshed_profile => "Updated the linked reaction profile".into(),
        0 => "No new calculation result".into(),
        1 => "Saved 1 calculation result".into(),
        count => format!("Saved {count} calculation results"),
    };
    lines.push(format!("{saved} · {}", output.display()));
    writeln!(out, "{}", lines.join("\n")).map_err(CliError::Stdout)?;
    Ok(summary.verified)
}

struct Summary {
    verdict: &'static str,
    barrier: Option<f64>,
    barrier_reference: Option<&'static str>,
    energy: Option<f64>,
    energy_reference: Option<&'static str>,
    results: usize,
    refreshed_profile: bool,
    verified: bool,
}

fn calculate(
    command: &TsRsk,
    diagnostics: &mut dyn FnMut(String),
) -> Result<(u64, Level, Summary), CliError> {
    let bytes = io::read_input(Some(&command.input), crate::pictures::MAX_BYTES)
        .map_err(CliError::Failed)?;
    let original = Document::from_native_file(&bytes).map_err(CliError::Failed)?;
    let view = View::read(&bytes);
    let reaction = select_arrow(&original, command.arrow)?;
    let arrow_id = reaction.arrow;
    if !command.force && command.output.symlink_metadata().is_ok() {
        return Err(CliError::Usage(format!(
            "{} exists; pass --force to replace",
            command.output.display()
        )));
    }
    let (mut doc, reviewed) = review_arrow(&original, &reaction, command, diagnostics)?;
    let mut level = doc
        .calc_level
        .as_ref()
        .map_or(Level::gas(XtbMethod::Gfn2Xtb), Level::from_doc);
    if let Some(method) = command.method {
        level.method = method;
    }
    if let Some(solvent) = command.solvent {
        level.solvent = solvent;
    }
    if reviewed.search.is_some() && level.method == XtbMethod::GfnFf {
        return Err(CliError::Usage(
            "GFN-FF: no transition-state search · choose GFN2-xTB or g-xTB".into(),
        ));
    }
    if command.method.is_some() || command.solvent.is_some() {
        doc.calc_level = Some(level.to_doc());
    }

    let labels = ProfileLabels {
        names: SpeciesNames::collect(&doc, [&reaction]),
        unit: command.unit,
    };
    let multiple_species =
        arrow::reaction_label(&doc, Some(&reaction), |_| None).has_multiple_species();
    if crate::reaction_mapping::reaction(&original, arrow_id).is_err() {
        let inferred = arrow::reaction_label(&doc, Some(&reaction), |atoms| {
            labels.names.for_atoms(&doc, atoms)
        });
        warn(
            diagnostics,
            format!("Arrow {arrow_id}: inferred roles · {}", inferred.title()),
        );
    }
    let endpoint_task = if reviewed.free_energy {
        CalcTask::OptFreq
    } else {
        CalcTask::Optimize
    };
    let initial_results = doc.science.results.len();
    let cancel = Cancel::default();
    let threads = reshiki_xtb_jobs::threads(0);
    let mut summary = Summary {
        verdict: "Endpoint energy only",
        barrier: None,
        barrier_reference: None,
        energy: None,
        energy_reference: None,
        results: 0,
        refreshed_profile: false,
        verified: false,
    };
    let mut orbital_results = Vec::new();
    let mut unverified = None;
    let fallback = if let Some(search) = reviewed.search {
        summary.verdict = "No transition state stored";
        let mut frozen = launch::prepare(
            &doc,
            arrow_id,
            search.plan,
            launch::Options {
                level,
                images: search.images,
                free_energy: reviewed.free_energy,
                endpoint_fallback: search.endpoint_fallback,
                automatic: reviewed.automatic,
                charge: search.charge,
                unpaired: search.unpaired,
            },
            |atoms| labels.names.for_atoms(&doc, atoms),
        )
        .map_err(CliError::Failed)?;
        // A 2→2 search starts from the encounter complex of its separated
        // species, which then give its reaction energy, as in the desktop.
        let encounter = frozen.search.plan.shape == (2, 2);
        let (start, separated) = if encounter {
            encounter_start(
                &mut doc,
                &mut frozen,
                (reviewed.species.clone(), endpoint_task),
                command,
                &labels,
                threads,
                &cancel,
                diagnostics,
            )
            .map(|(start, batch)| (start, Some(batch)))
        } else {
            build(
                &doc,
                &frozen.search.plan.start_atoms,
                (frozen.charge, frozen.unpaired),
                CalcTask::Energy,
                threads,
                &cancel,
                diagnostics,
            )
            .map(|start| (Some(start), None))
        }
        .map_err(CliError::Failed)?;
        let searched = start.map(|start| {
            let report = ts_search::run(
                &start.launch,
                &frozen.search,
                &launch::drawn_bonds(&doc, &frozen.search.plan),
                SearchPath::New(frozen.search.images),
                &cancel,
                |_| ControlFlow::Continue(()),
                ThermoScope::Endpoints,
            );
            (report, start)
        });
        match searched {
            Some((Ok(report), start)) => {
                let finished = ts_search::finish_report(
                    report,
                    ts_search::ReportMetadata {
                        method: level.method,
                        arrow: arrow_id,
                        refined_from: None,
                        free_energy: reviewed.free_energy,
                        mapping: &frozen.mapping,
                        context: &frozen.context,
                    },
                    command.keep_full,
                );
                let assessment = assess_result(&finished.result, Some(&finished.extras));
                let discovered = finished.discovered.as_ref();
                let segments = discovered.map_or(&[][..], |path| path.segments.as_slice());
                let stored = store(
                    &mut doc,
                    StoreInput {
                        launch: &start.launch,
                        frames: &finished.frames,
                        result: &finished.result,
                        generated: start.staged.as_ref(),
                        same_source: true,
                        segments,
                        accepted: None,
                        pushed: false,
                        energy_arrow: None,
                        withheld: start
                            .staged
                            .as_ref()
                            .is_some_and(|model| model.replaces_encounter()),
                    },
                    command.keep_stereo_change,
                    diagnostics,
                    |before, doc, details| {
                        labels.refresh_search(
                            before,
                            doc,
                            details,
                            &start.launch.atoms,
                            (
                                assessment.refined_kcal,
                                separated
                                    .as_ref()
                                    .map(|(species, batch)| (species.as_slice(), batch)),
                            ),
                            discovered,
                        )
                    },
                )
                .map_err(CliError::Failed)?;
                let separated_energy = separated.as_ref().map(|(_, batch)| batch.totals.energy);
                // Saved with the search, as in the desktop, so a reopened
                // card reads the barrier from the separated species.
                let stored = match (stored, separated) {
                    (Some(result), Some((_, batch)))
                        if batch.totals.separated_barrier(&result).is_some() =>
                    {
                        let index = doc
                            .science
                            .results
                            .iter()
                            .position(|saved| Arc::ptr_eq(&saved.result, &result));
                        if let Err(reason) = batch.record_separated(&mut doc.science, &result) {
                            warn(
                                diagnostics,
                                format!(
                                    "Could not save the reaction energy with the drawing. {reason}"
                                ),
                            );
                        }
                        index
                            .and_then(|index| doc.science.results.get(index))
                            .map(|saved| Arc::clone(&saved.result))
                    }
                    (stored, _) => stored,
                };
                if let Some(result) = &stored {
                    summary.barrier = assessment.refined_kcal;
                    summary.barrier_reference = encounter.then_some("from the encounter complex");
                    summary.verified = discovered.map_or_else(
                        || summary.barrier.is_some(),
                        |path| !path.segments.is_empty() && path.gaps.is_empty(),
                    );
                    summary.verdict = match (discovered.is_some(), summary.verified) {
                        (true, true) => "Verified discovered route",
                        (true, false) => "Incomplete discovered route",
                        (false, true) => "Verified transition state",
                        (false, false) => "Unverified transition-state candidate",
                    };
                    if let Some(energy) = separated_energy {
                        summary.energy = Some(energy);
                        summary.energy_reference = Some("separated species");
                    } else if summary.verified || discovered.is_some() {
                        summary.energy = reaction_energy::reaction_energy_kcal(result);
                        summary.energy_reference = saved_search(result)
                            .and_then(|search| search.context.as_ref()?.endpoint_complex)
                            .unwrap_or(multiple_species)
                            .then_some("optimized complex");
                    }
                    orbital_results.push(Arc::clone(result));
                    orbital_results.extend(segments.iter().map(|segment| Arc::clone(&segment.ts)));
                }
                if let Some(path) = discovered {
                    for gap in &path.gaps {
                        warn(diagnostics, &gap.reason);
                    }
                    None
                } else if let Some(reason) = assessment.fallback_reason {
                    warn(diagnostics, reason);
                    unverified = stored;
                    frozen.endpoint_fallback
                } else {
                    None
                }
            }
            Some((Err(error), _)) => {
                diagnostics(format!(
                    "{ERROR_PREFIX}Barrier search failed: {}",
                    worker_error(&error)
                ));
                frozen.endpoint_fallback
            }
            // The 2→2 species finished, but their complex could not start a
            // search: their energies stand, reused without running again.
            None => Some(reviewed.species),
        }
    } else {
        if let Some(refusal) = reviewed.barrier_refusal {
            warn(diagnostics, refusal.reason());
        }
        Some(reviewed.species)
    };
    let mut refreshed_profile = false;
    if let Some(species) = fallback {
        let batch_species = species.clone();
        let endpoints = Batch::new(&doc, arrow_id, species, endpoint_task, level)
            .map_err(|error| match error {
                StartError::InvalidTerms => {
                    "Review the reaction species before calculating its energy".into()
                }
                StartError::MissingReaction => StopReason::ReactionChanged.to_string(),
            })
            .and_then(|mut batch| {
                run_batch(
                    &mut doc,
                    &mut batch,
                    (command, false),
                    &labels,
                    threads,
                    &cancel,
                    diagnostics,
                )
            });
        match endpoints {
            Ok(endpoints) => {
                summary.energy = Some(endpoints.totals.energy);
                summary.energy_reference = multiple_species.then_some("separated species");
                if let Some(source) = unverified {
                    if let Err(error) = endpoints.record(&mut doc.science, &source) {
                        warn(diagnostics, error);
                    }
                } else {
                    summary.verdict = "Endpoint energy only";
                }
                let mut refreshed = doc.clone();
                if labels.refresh_arrow(
                    &mut refreshed,
                    arrow_id,
                    None,
                    Some((&batch_species, &endpoints)),
                ) {
                    warn(diagnostics, "The profile energy zero was reset.");
                }
                if refreshed != doc {
                    match replace(&doc, &mut refreshed) {
                        Ok(()) => {
                            doc = refreshed;
                            refreshed_profile = true;
                        }
                        Err(reason) => warn(diagnostics, reason.message()),
                    }
                }
            }
            Err(error) => warn(diagnostics, error),
        }
    }

    for result in orbital_results {
        if let Some(path) = orbitals::needs_calculation(&result) {
            let cache = &path.orbitals;
            let attached = doc
                .science
                .results
                .iter()
                .any(|s| orbitals::owns_cache(&s.result, cache));
            if let Err(error) = orbitals::calculate(&result, &cancel, |_, _| {})
                .and_then(|diagram| orbitals::publish(&mut doc.science, cache, attached, diagram))
            {
                warn(diagnostics, format!("Path orbitals: {error}"));
            }
        }
    }

    summary.results = doc.science.results.len().saturating_sub(initial_results);
    summary.refreshed_profile = refreshed_profile;
    // The output asked for is written even when the run changed nothing.
    let saved = doc.file_json_with_view(view).map_err(CliError::Failed)?;
    io::write_output(&command.output, &saved, command.force).map_err(CliError::Failed)?;
    Ok((arrow_id, level, summary))
}

fn select_arrow(doc: &Document, requested: Option<u64>) -> Result<Reaction, CliError> {
    let previews = reactions::Previews::new(doc);
    if let Some(id) = requested {
        return previews
            .preview(id)
            .map_err(|reason| CliError::Usage(format!("Arrow {id}: {reason}")));
    }
    let candidates: Vec<_> = doc
        .arrows
        .iter()
        .map(|a| (a, previews.preview(a.id)))
        .collect();
    let mut eligible = candidates
        .iter()
        .filter_map(|(_, result)| result.as_ref().ok());
    // Either arrow around a drawn transition state selects the same step.
    if let Some(reaction) = eligible.next()
        && eligible.all(|other| other.arrow == reaction.arrow)
    {
        return Ok(reaction.clone());
    }
    let mut lines = vec!["Select a reaction arrow with --arrow ID.".to_owned()];
    if candidates.is_empty() {
        lines.push("The drawing has no arrows.".into());
    }
    for (item, result) in candidates {
        let description = result.map_or_else(str::to_owned, |reaction| {
            arrow::reaction_label(doc, Some(&reaction), |_| None).title()
        });
        lines.push(format!("  {} ({}) · {description}", item.id, item.kind));
    }
    Err(CliError::Usage(lines.join("\n")))
}

fn review_arrow(
    doc: &Document,
    reaction: &Reaction,
    command: &TsRsk,
    diagnostics: &mut dyn FnMut(String),
) -> Result<(Document, ReviewedArrow), CliError> {
    let id = reaction.arrow;
    let drawn_ts = species::has_drawn_transition_state(doc, reaction);
    if drawn_ts {
        warn(
            diagnostics,
            "A drawn endpoint is marked as a transition state.",
        );
    }
    let candidate = review::review(
        doc,
        id,
        Choices {
            atom_pairs: command.pins.clone(),
            ..Choices::default()
        },
    );
    let usage = |reason: &str| CliError::Usage(reason.to_owned());
    let reviewed = match &candidate {
        Review::Scheme => return Err(usage(&format!("Arrow {id} uses a resting-state scheme."))),
        Review::Refused(reason) => return Err(usage(reason)),
        _ if drawn_ts && !command.accept_proposed => {
            return Err(usage(
                "Review the drawn endpoint or pass --accept-proposed to run.",
            ));
        }
        Review::Arrow(reviewed) => reviewed,
    };
    let run = reviewed.run().map_err(usage)?;
    if !reviewed.is_energy_mode() && reviewed.mapping_uncertain() && !command.accept_proposed {
        return Err(usage(
            "The proposed atom map is ambiguous. Use --pin A:B or --accept-proposed.",
        ));
    }
    let hydrogen = run
        .species
        .iter()
        .find(|s| s.atoms.is_empty())
        .map(|s| s.coefficient);
    if let Some(note) = species::ignored(doc, reaction, hydrogen) {
        for line in note.lines() {
            warn(diagnostics, line);
        }
    }
    if run.search.is_some()
        && let Ok(shape) = species::shape(doc, reaction)
        && let Some(note) = species::target_stereo_note(doc, reaction, shape, |d, atoms| {
            crate::naming::selected_identity(d, atoms)
                .ok()
                .map(|id| id.smiles)
        })
    {
        warn(diagnostics, note);
    }
    let (mut accepted, reviewed) = review::accept(candidate).map_err(CliError::Usage)?;
    replace(doc, &mut accepted).map_err(|error| CliError::Failed(error.message().into()))?;
    Ok((accepted, reviewed))
}

fn replace(before: &Document, doc: &mut Document) -> Result<(), transaction::Rejection> {
    if let Some((edit, _)) = transaction::reconcile_replacement(doc, before)? {
        edit.commit(doc, &mut History::default(), false);
    }
    Ok(())
}

fn build(
    doc: &Document,
    atoms: &[u64],
    (charge, unpaired): (i32, u32),
    task: CalcTask,
    threads: u32,
    cancel: &Cancel,
    diagnostics: &mut dyn FnMut(String),
) -> Result<Start, String> {
    let start =
        calculation_model::start(doc, atoms, charge, Some(unpaired), threads, cancel, |_| {})
            .map_err(|error| error.to_string())?;
    let count = start.launch.frame.numbers.len();
    let limit = task.limit();
    if count > limit {
        return Err(format!(
            "xTB allows {limit} atoms for this calculation; the structure has {count}."
        ));
    }
    for note in &start.notes {
        warn(diagnostics, note);
    }
    Ok(start)
}

/// The separated species a 2→2 run optimized, with their energies.
type Separated = (Vec<Species>, EndpointResult);

/// A 2→2 search starts, as in the desktop, from its reactants' encounter
/// complex: the reactants are optimized at the search's level first, then
/// the complex in the drawing for this route and level is reused, or one is
/// built from those geometries.
#[allow(clippy::too_many_arguments)]
fn encounter_start(
    doc: &mut Document,
    frozen: &mut launch::Frozen,
    (species, task): (Vec<Species>, CalcTask),
    command: &TsRsk,
    labels: &ProfileLabels,
    threads: u32,
    cancel: &Cancel,
    diagnostics: &mut dyn FnMut(String),
) -> Result<(Option<Start>, Separated), String> {
    let mut batch = Batch::new(doc, frozen.arrow, species, task, frozen.search.level)
        .map_err(|_| "Review the reaction species before calculating its barrier".to_owned())?;
    let separated = run_batch(
        doc,
        &mut batch,
        (command, true),
        labels,
        threads,
        cancel,
        diagnostics,
    )?;
    // As in the desktop, a complex that can't be placed or launched leaves
    // the species energies just calculated.
    let start = encounter_launch(doc, frozen, &batch, diagnostics)
        .map_err(|reason| diagnostics(format!("{ERROR_PREFIX}Barrier search failed: {reason}")))
        .ok();
    Ok((start, (batch.species().to_vec(), separated)))
}

/// The encounter complex a 2→2 search starts from: the saved one when it
/// fits, else one placed from the reactants `batch` optimized.
fn encounter_launch(
    doc: &Document,
    frozen: &mut launch::Frozen,
    batch: &Batch,
    diagnostics: &mut dyn FnMut(String),
) -> Result<Start, String> {
    let request = &frozen.search;
    let atoms = &request.plan.start_atoms;
    let state = (frozen.charge, frozen.unpaired);
    let fits = |model: &Model3d, frame: &Frame| {
        encounter::fits(
            model,
            &request.plan,
            request.level,
            request.free_energy,
            frame,
        )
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
            let reactants = batch
                .reactant_frames(doc)
                .ok_or("the reactants have no optimized geometry at this level")?;
            let model = encounter::model(
                doc,
                &reactants,
                &request.plan,
                request.level,
                request.free_energy,
            )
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
    frozen.search.placed_hydrogens = encounter::placed_hydrogens(models, &launch.frame, fits);
    let (count, limit) = (launch.frame.numbers.len(), CalcTask::Energy.limit());
    if count > limit {
        return Err(format!(
            "xTB allows {limit} atoms for this calculation; the structure has {count}."
        ));
    }
    for note in stages::build_notes(doc, &launch, staged.as_ref()) {
        warn(diagnostics, note);
    }
    Ok(Start {
        launch,
        staged,
        notes: Vec::new(),
    })
}

fn store(
    doc: &mut Document,
    input: StoreInput<'_>,
    keep_stereo_change: bool,
    diagnostics: &mut dyn FnMut(String),
    refresh: impl FnOnce(&Document, &mut Document, &calculation_result::StoreDetails) -> bool,
) -> Result<Option<Arc<CalcResult>>, String> {
    let launch = input.launch;
    let frames = input.frames;
    let mut prepared =
        calculation_result::prepare_store(doc, input).map_err(|error| error.to_string())?;
    let decision = match prepared.decision(launch, frames, false) {
        StoreDecision::PauseForStereoReview(changes) => {
            let reason = match changes {
                Ok(changes) if changes.len() == 1 => {
                    "Endpoint optimization changed stereochemistry at 1 site.".into()
                }
                Ok(changes) => format!(
                    "Endpoint optimization changed stereochemistry at {} sites.",
                    changes.len()
                ),
                Err(error) => format!("The stereo check could not run: {error}."),
            };
            if !keep_stereo_change {
                warn(
                    diagnostics,
                    format!("{reason} Result discarded. Use --keep-stereo-change to apply it."),
                );
                return Ok(None);
            }
            warn(diagnostics, reason);
            prepared.decision(launch, frames, true)
        }
        decision => decision,
    };
    if let StoreDecision::ProceedWithNote(note) = decision {
        warn(diagnostics, note);
    }
    let (staged, details) = prepared.for_figure_refresh();
    for error in &details.segment_errors {
        warn(diagnostics, format!("Could not save a path step: {error}"));
    }
    if let Some(error) = &details.geometry_error {
        warn(
            diagnostics,
            format!("The geometry was not applied: {error}."),
        );
    }
    if let Some(orbitals) = &details.orbitals {
        orbitals.relink(staged, &launch.atoms, &details.result_key);
    }
    if refresh(doc, staged, details) {
        warn(diagnostics, "The profile energy zero was reset.");
    }
    let committed =
        calculation_result::commit_store(prepared).map_err(|error| error.message().to_owned())?;
    *doc = committed.document;
    committed.edit.commit(doc, &mut History::default(), false);
    Ok(committed.details.stored(doc).map(|r| Arc::clone(&r.result)))
}

// The desktop caption queue names identities once and remembers failed requests.
struct SpeciesNames(HashMap<String, Option<String>>);

impl SpeciesNames {
    fn collect<'a>(doc: &Document, reactions: impl IntoIterator<Item = &'a Reaction>) -> Self {
        let mut names = HashMap::new();
        let runtime = tokio::runtime::Handle::current();
        for reaction in reactions {
            let molecules = reaction
                .reactants
                .iter()
                .chain(&reaction.products)
                .flat_map(|term| reactions::molecules(doc, &term.atoms));
            for atoms in molecules {
                if crate::xtb_data::species::drawn_name(doc, &atoms).is_some()
                    || reactions::legacy_species_caption(doc, reaction, &atoms).is_some()
                {
                    continue;
                }
                let Ok(identity) = naming::selected_identity(doc, &atoms) else {
                    continue;
                };
                names.entry(identity.smiles.clone()).or_insert_with(|| {
                    runtime
                        .block_on(naming::generate_name(&identity, naming::Cancel::default()))
                        .ok()?
                        .systematic_name
                        .filter(|name| !name.trim().is_empty())
                });
            }
        }
        Self(names)
    }

    fn for_atoms(&self, doc: &Document, atoms: &[u64]) -> Option<String> {
        let identity = naming::selected_identity(doc, atoms).ok()?;
        self.0.get(&identity.smiles)?.clone()
    }
}

struct ProfileLabels {
    names: SpeciesNames,
    unit: EnergyUnit,
}

impl ProfileLabels {
    fn refresh_search(
        &self,
        before: &Document,
        doc: &mut Document,
        details: &calculation_result::StoreDetails,
        atoms: &[Option<u64>],
        (barrier, separated): (Option<f64>, Option<(&[Species], &EndpointResult)>),
        discovered: Option<&DiscoveredPath>,
    ) -> bool {
        let Some(arrow_id) = details.reaction_arrow else {
            return false;
        };
        let Some(stored) = details.stored(doc) else {
            return false;
        };
        let result = Arc::clone(&stored.result);
        let current = details.attached.freshness == Freshness::Current;
        let mut reset =
            current && self.refresh_arrow(doc, arrow_id, Some((&result, barrier)), separated);
        if let Some(discovered) = discovered
            && arrow::bound_arrow(before, arrow_id, atoms).is_some()
            && let Some((plan, value, _)) =
                path::from_search(doc, arrow_id, &result, discovered, |atoms| {
                    self.names.for_atoms(doc, atoms)
                })
        {
            let report = path::Report {
                steps: vec![Some(value)],
                ..Default::default()
            };
            reset |= path::refresh_linked(doc, before, &plan, &report, self.unit, |_| {});
        }
        reset
    }

    /// `batch`: species energies this run calculated, with the species.
    fn refresh_arrow(
        &self,
        doc: &mut Document,
        arrow_id: u64,
        search: Option<(&Arc<CalcResult>, Option<f64>)>,
        batch: Option<(&[Species], &EndpointResult)>,
    ) -> bool {
        let Some(reaction) = profile::linked_reaction(doc, arrow_id) else {
            return false;
        };
        let endpoints = batch.map(|(_, batch)| batch);
        if !profile::is_new_arrow_answer(doc, search.map(|(r, _)| r), batch.is_some(), endpoints) {
            return false;
        }
        // The card's answer: this run's search, else the arrow's saved one,
        // which the desktop's card keeps while species run.
        let (result, stale, refined_kcal) = match search {
            Some((result, barrier)) => (Some(Arc::clone(result)), false, barrier),
            None => profile::saved_arrow_search(doc, arrow_id).map_or(
                (None, false, None),
                |(result, stale)| {
                    let refined = assess_result(result, None).refined_kcal;
                    (Some(Arc::clone(result)), stale, refined)
                },
            ),
        };
        let answer = profile::Answer {
            search: result.as_deref(),
            stale,
            refined_kcal,
            batch: endpoints,
        };
        let names = || {
            arrow::reaction_label(doc, Some(&reaction), |atoms| {
                self.names.for_atoms(doc, atoms)
            })
            .endpoint_names()
        };
        let species_batches = batch.map(|(species, batch)| (species, batch.clone()));
        profile::arrow_profile(doc, &reaction, answer, species_batches, names, self.unit)
            .is_some_and(|fresh| profile::refresh_arrow(doc, fresh))
    }
}

/// `for_search`: the species a 2→2 search starts from, whose own models
/// leave its encounter complex in the drawing, as in the desktop.
fn run_batch(
    doc: &mut Document,
    batch: &mut Batch,
    (command, for_search): (&TsRsk, bool),
    labels: &ProfileLabels,
    threads: u32,
    cancel: &Cancel,
    diagnostics: &mut dyn FnMut(String),
) -> Result<EndpointResult, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    loop {
        let (atoms, config, launch) = match batch
            .step(doc, threads)
            .map_err(|reason| reason.to_string())?
        {
            Step::Reused => continue,
            Step::Complete(endpoints) => {
                // As in the desktop after a species batch, a current 2→2
                // search whose reference these species now are saves them,
                // so a reopened card reads what a profile drew from them.
                let updates: Vec<_> = reaction_energy::separated_updates(
                    doc,
                    batch.arrow(),
                    |search| profile::saved_stale(doc, search),
                    |search| {
                        reaction_energy::separated_batch(
                            doc,
                            search,
                            [(batch.species(), endpoints.clone())],
                        )
                    },
                )
                .into_iter()
                .map(|(search, update)| (Arc::clone(search), update))
                .collect();
                for (search, update) in updates {
                    if let Err(reason) = update.record_separated(&mut doc.science, &search) {
                        warn(
                            diagnostics,
                            format!(
                                "Could not save the reaction energy with the drawing. {reason}"
                            ),
                        );
                    }
                }
                return Ok(endpoints);
            }
            Step::Run {
                atoms,
                config,
                launch,
            } => (atoms, config, launch),
        };
        let Start {
            mut launch, staged, ..
        } = match launch {
            Some(launch) => Start {
                launch,
                staged: None,
                notes: Vec::new(),
            },
            None => build(
                doc,
                &atoms,
                (config.charge, config.unpaired),
                config.task,
                threads,
                cancel,
                diagnostics,
            )?,
        };
        let job = calculation_result::job(&config, &mut launch);
        let started = Instant::now();
        let report = reshiki_xtb_jobs::run::run(&executable, job, cancel, |_| {})
            .map_err(|error| worker_error(&error))?;
        if report.computed.near_degenerate {
            warn(diagnostics, reshiki_xtb_jobs::XTB_NEAR_DEGENERATE);
        }
        let converted = calculation_result::from_report(&config, &launch, &report, || {
            calculation_result::ReportMetadata {
                seconds: started.elapsed().as_secs_f64(),
                finished: Some(
                    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                ),
                keep_full: command.keep_full,
            }
        })
        .map_err(|error| error.to_string())?;
        if atoms.is_empty() {
            batch
                .accept_hydrogen(doc, converted.result, converted.frames.into_iter().next())
                .map_err(|reason| reason.to_string())?;
            continue;
        }
        let arrow_id = batch.arrow();
        let saved = store(
            doc,
            StoreInput {
                launch: &launch,
                frames: &converted.frames,
                result: &converted.result,
                generated: staged.as_ref(),
                same_source: true,
                accepted: None,
                pushed: false,
                segments: &[],
                energy_arrow: Some(arrow_id),
                withheld: for_search
                    && staged
                        .as_ref()
                        .is_some_and(|model| model.replaces_encounter()),
            },
            command.keep_stereo_change,
            diagnostics,
            |_, staged, _| {
                let endpoints = batch.finishing_result(staged);
                labels.refresh_arrow(
                    staged,
                    arrow_id,
                    None,
                    endpoints.as_ref().map(|e| (batch.species(), e)),
                )
            },
        )?;
        if saved.is_none() {
            return Err("Reaction energy stopped after the stereo check.".into());
        }
        batch
            .accept_stored(doc)
            .map_err(|reason| reason.to_string())?;
    }
}

fn worker_error(failure: &Failure) -> String {
    match failure {
        Failure::Worker { error, .. } => format!("{failure} ({error})"),
        Failure::Crashed {
            details: Some(details),
            ..
        } => format!("{failure} ({details})"),
        _ => failure.to_string(),
    }
}

fn warn(diagnostics: &mut dyn FnMut(String), note: impl std::fmt::Display) {
    diagnostics(format!("{WARNING_PREFIX}{note}"));
}

#[cfg(test)]
mod tests;
