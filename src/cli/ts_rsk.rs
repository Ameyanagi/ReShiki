//! Run a drawing's reaction using the desktop calculation and storage pipeline.
use super::{ERROR_PREFIX, WARNING_PREFIX, args::TsRsk, host::CliError, io};
use crate::{
    calculation_model::{self, Start},
    calculation_result::{self, CalcTask, StoreDecision, StoreInput},
    document::{Document, History, View},
    graphics::EnergyUnit,
    qcdata::{CalcResult, XtbMethod},
    reaction_energy::{self, Batch, EndpointResult, StartError, Step, StopReason},
    reaction_profile::{self as profile, path},
    reactions::{
        self, Reaction,
        review::{self, Choices, Review, ReviewedArrow, species},
        ts_plan::TsPlanError,
    },
    science::Freshness,
    transaction,
    ts_search::{self, DiscoveredPath, SearchPath, ThermoScope, launch, orbitals},
    xtb_data::{Level, arrow, ts::assess_result},
};
use reshiki_xtb_jobs::Failure;
use reshiki_xtb_worker::client::Cancel;
use std::{io::Write, ops::ControlFlow, sync::Arc, time::Instant};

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
    for (label, energy) in [
        ("Barrier", summary.barrier),
        ("Reaction energy", summary.energy),
    ] {
        if let Some(energy) = energy {
            lines.push(format!("{label} · {}", unit.format(energy)));
        }
    }
    let saved = match summary.results {
        0 if summary.saved => "Updated the linked reaction profile".into(),
        0 => "No calculation result saved".into(),
        count => format!("Saved {count} calculation result(s)"),
    };
    lines.push(if summary.saved {
        format!("{saved} · {}", output.display())
    } else {
        saved
    });
    writeln!(out, "{}", lines.join("\n")).map_err(CliError::Stdout)?;
    Ok(summary.verified)
}

struct Summary {
    verdict: &'static str,
    barrier: Option<f64>,
    energy: Option<f64>,
    results: usize,
    saved: bool,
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
        return Err(CliError::Failed(format!(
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

    let initial_results = doc.science.results.len();
    let cancel = Cancel::default();
    let threads = reshiki_xtb_jobs::threads(0);
    let mut summary = Summary {
        verdict: "Endpoint energy only",
        barrier: None,
        energy: None,
        results: 0,
        saved: false,
        verified: false,
    };
    let mut orbital_results = Vec::new();
    let mut unverified = None;
    let fallback = if let Some(search) = reviewed.search {
        summary.verdict = "No transition state stored";
        let frozen = launch::prepare(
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
            |_| None,
        )
        .map_err(CliError::Failed)?;
        let start = build(
            &doc,
            &frozen.search.plan.start_atoms,
            (frozen.charge, frozen.unpaired),
            CalcTask::Energy,
            threads,
            &cancel,
            diagnostics,
        )
        .map_err(CliError::Failed)?;
        match ts_search::run(
            &start.launch,
            &frozen.search,
            &launch::drawn_bonds(&doc, &frozen.search.plan),
            SearchPath::New(frozen.search.images),
            &cancel,
            |_| ControlFlow::Continue(()),
            ThermoScope::Endpoints,
        ) {
            Ok(report) => {
                let mut finished = ts_search::finish_report(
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
                if command.keep_full
                    && let Some(path) = &mut finished.discovered
                {
                    for segment in &mut path.segments {
                        Arc::make_mut(&mut segment.ts).keep_full = true;
                    }
                }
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
                    },
                    command.keep_stereo_change,
                    diagnostics,
                    |before, doc, details| {
                        refresh_search(
                            before,
                            doc,
                            details,
                            &start.launch.atoms,
                            assessment.refined_kcal,
                            discovered,
                            command.unit,
                        )
                    },
                )
                .map_err(CliError::Failed)?;
                if let Some(stored) = stored {
                    let verified_path = discovered.is_some_and(|path| {
                        path.order.len() > 2
                            && path.gaps.is_empty()
                            && path.order.windows(2).all(|edge| {
                                path.segments
                                    .iter()
                                    .any(|s| edge == [s.reactant, s.product].as_slice())
                            })
                    });
                    summary.barrier = assessment.refined_kcal;
                    summary.verified = summary.barrier.is_some() || verified_path;
                    summary.verdict = if verified_path {
                        "Verified discovered route"
                    } else if summary.verified {
                        "Verified transition state"
                    } else if discovered.is_some() {
                        "Incomplete discovered route"
                    } else {
                        "Unverified transition-state candidate"
                    };
                    if summary.verified || discovered.is_some() {
                        summary.energy = reaction_energy::reaction_energy_kcal(&stored);
                    }
                    orbital_results.push(Arc::clone(&stored));
                    orbital_results.extend(segments.iter().map(|segment| Arc::clone(&segment.ts)));
                    if let Some(path) = discovered {
                        for gap in &path.gaps {
                            warn(diagnostics, &gap.reason);
                        }
                        None
                    } else if let Some(reason) = assessment.fallback_reason {
                        warn(diagnostics, reason);
                        unverified = Some(stored);
                        frozen.endpoint_fallback
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            Err(error) => {
                diagnostics(format!(
                    "{ERROR_PREFIX}Barrier search failed: {}",
                    worker_error(&error)
                ));
                frozen.endpoint_fallback
            }
        }
    } else {
        if let Some(reason) = reviewed.barrier_refusal {
            warn(diagnostics, reason);
        }
        Some(reviewed.species)
    };
    let mut refreshed_profile = false;
    if let Some(species) = fallback {
        let endpoints = Batch::new(&doc, arrow_id, species, CalcTask::Optimize, level)
            .map_err(|error| match error {
                StartError::InvalidTerms => {
                    "Review the reaction species before calculating its energy".into()
                }
                StartError::MissingReaction => batch_error(StopReason::ReactionChanged),
            })
            .and_then(|mut batch| {
                run_batch(&mut doc, &mut batch, command, threads, &cancel, diagnostics)
            });
        match endpoints {
            Ok(endpoints) => {
                summary.energy = Some(endpoints.totals.energy);
                if let Some(source) = unverified {
                    if let Err(error) = endpoints.record(&mut doc.science, &source) {
                        warn(diagnostics, error);
                    }
                } else {
                    summary.verdict = "Endpoint energy only";
                }
                let mut refreshed = doc.clone();
                if refresh_arrow(
                    &mut refreshed,
                    arrow_id,
                    None,
                    Some(&endpoints),
                    command.unit,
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
    summary.saved = summary.results > 0 || refreshed_profile;
    if summary.saved {
        let saved = doc.file_json_with_view(view).map_err(CliError::Failed)?;
        io::write_output(&command.output, &saved, command.force).map_err(CliError::Failed)?;
    }
    Ok((arrow_id, level, summary))
}

fn select_arrow(doc: &Document, requested: Option<u64>) -> Result<Reaction, CliError> {
    let previews = reactions::Previews::new(doc);
    if let Some(id) = requested {
        if arrow::arrow_has_resting_state(doc, id) {
            return Err(CliError::Usage(format!(
                "Arrow {id} uses a resting-state scheme."
            )));
        }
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
    if let Some(reaction) = eligible.next()
        && eligible.next().is_none()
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
    if crate::reaction_mapping::reaction(doc, id).is_err() {
        let inferred = arrow::reaction_label(doc, Some(reaction), |_| None).title();
        warn(
            diagnostics,
            format!("Arrow {id}: inferred roles · {inferred}"),
        );
    }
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
        Review::Arrow(reviewed) => reviewed,
    };
    let run = reviewed.run().map_err(usage)?;
    // Energy alone is available for a valid map with no change. A failed
    // or unresolvable isotope map has no proposal to accept.
    if let Some(reason) = &run.barrier_refusal
        && (reason == &TsPlanError::UnmappedIsotopeHydrogen.to_string()
            || (reviewed.mapping_uncertain() && reason != &TsPlanError::NoChange.to_string()))
    {
        return Err(usage(reason));
    }
    if drawn_ts && !command.accept_proposed {
        return Err(usage(
            "Review the drawn endpoint or pass --accept-proposed to run.",
        ));
    }
    if reviewed.mapping_uncertain() && !command.accept_proposed {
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
    atom_limit(atoms.len(), task)?;
    let start = calculation_model::start(doc, atoms, charge, unpaired, threads, cancel, |_| {})
        .map_err(|error| error.to_string())?;
    atom_limit(start.launch.frame.numbers.len(), task)?;
    for note in &start.notes {
        warn(diagnostics, note);
    }
    Ok(start)
}

fn atom_limit(count: usize, task: CalcTask) -> Result<(), String> {
    let limit = task.limit();
    if count > limit {
        return Err(format!(
            "xTB allows {limit} atoms for this calculation; the structure has {count}."
        ));
    }
    Ok(())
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
                Ok(changes) => format!(
                    "Endpoint optimization changed stereochemistry at {} site(s).",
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

fn refresh_search(
    before: &Document,
    doc: &mut Document,
    details: &calculation_result::StoreDetails,
    atoms: &[Option<u64>],
    barrier: Option<f64>,
    discovered: Option<&DiscoveredPath>,
    unit: EnergyUnit,
) -> bool {
    let Some(arrow_id) = details.reaction_arrow else {
        return false;
    };
    let Some(stored) = details.stored(doc) else {
        return false;
    };
    let result = Arc::clone(&stored.result);
    let current = details.attached.freshness == Freshness::Current;
    let mut reset = current && refresh_arrow(doc, arrow_id, Some((&result, barrier)), None, unit);
    if let Some(discovered) = discovered
        && arrow::bound_arrow(before, arrow_id, atoms).is_some()
        && let Some((plan, value, _)) =
            path::from_search(doc, arrow_id, &result, discovered, |_| None)
    {
        let report = path::Report {
            steps: vec![Some(value)],
            ..Default::default()
        };
        reset |= path::refresh_linked(doc, before, &plan, &report, unit, |_| {});
    }
    reset
}

fn refresh_arrow(
    doc: &mut Document,
    arrow_id: u64,
    search: Option<(&Arc<CalcResult>, Option<f64>)>,
    batch: Option<&EndpointResult>,
    unit: EnergyUnit,
) -> bool {
    let Some(reaction) = profile::linked_reaction(doc, arrow_id) else {
        return false;
    };
    if !profile::is_new_arrow_answer(doc, search.map(|(r, _)| r), batch.is_some(), batch) {
        return false;
    }
    let energies =
        search.and_then(|(r, barrier)| Some((r.as_ref(), profile::search_energies(r, barrier)?)));
    profile::resolved_profile(
        doc,
        &reaction,
        energies,
        false,
        batch,
        || arrow::reaction_label(doc, Some(&reaction), |_| None).endpoint_names(),
        unit,
    )
    .is_some_and(|fresh| profile::refresh_arrow(doc, fresh))
}

fn run_batch(
    doc: &mut Document,
    batch: &mut Batch,
    command: &TsRsk,
    threads: u32,
    cancel: &Cancel,
    diagnostics: &mut dyn FnMut(String),
) -> Result<EndpointResult, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    loop {
        let (atoms, config, launch) = match batch.step(doc, threads).map_err(batch_error)? {
            Step::Reused => continue,
            Step::Complete(endpoints) => return Ok(endpoints),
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
                .map_err(batch_error)?;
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
            },
            command.keep_stereo_change,
            diagnostics,
            |_, staged, _| {
                let endpoints = batch.finishing_result(staged);
                refresh_arrow(staged, arrow_id, None, endpoints.as_ref(), command.unit)
            },
        )?;
        if saved.is_none() {
            return Err("Reaction energy stopped after the stereo check.".into());
        }
        batch.accept_stored(doc).map_err(batch_error)?;
    }
}

fn batch_error(reason: StopReason) -> String {
    let reason = match reason {
        StopReason::ReactionChanged => "the reaction changed",
        StopReason::StaleResult => "a species result is stale",
        StopReason::SpeciesNotConverged => "the species optimization did not converge",
        StopReason::HydrogenNotConverged => "the H₂ optimization did not converge",
    };
    format!("Reaction energy stopped: {reason}")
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
