//! Transition-state searches using the isolated xTB or molecular MLIP worker.

mod geometry;
mod output;
#[cfg(any(feature = "xtb", feature = "mlip"))]
mod source;
#[cfg(all(test, feature = "xtb"))]
pub(super) mod tests;
#[cfg(any(feature = "xtb", feature = "mlip"))]
mod worker;

#[cfg(any(feature = "xtb", feature = "mlip"))]
use crate::cli::{args::Ts, calc::Geometry, host::CliError};
#[cfg(any(feature = "xtb", feature = "mlip"))]
use reshiki_optimize::{
    ANGSTROM_PER_BOHR,
    ts::{self, Event, Search, Stage, TsOptions},
};
#[cfg(any(feature = "xtb", feature = "mlip"))]
use reshiki_xtb_worker::{
    client::{Cancel, Limits},
    protocol::{Conventions, Open, Units},
};
#[cfg(any(feature = "xtb", feature = "mlip"))]
use std::{io::Write, ops::ControlFlow, time::Instant};
#[cfg(any(feature = "xtb", feature = "mlip"))]
use worker::Worker;

#[cfg(any(feature = "xtb", feature = "mlip"))]
pub(super) fn run(
    mut command: Ts,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<bool, CliError> {
    if command.method != reshiki_xtb_worker::protocol::Method::Mlip && !reshiki_xtb_worker::INCLUDED
    {
        return Err(CliError::Failed(
            "xTB is not included in this build. Use --method orbmol-v2 for MLIP.".into(),
        ));
    }
    output::check_destinations(&command).map_err(CliError::Failed)?;
    let mut partial = output::PartialRun::default();
    let result = match run_search(&mut command, &mut partial, out, err) {
        Err(CliError::Failed(reason)) => {
            let _ = writeln!(err, "{}{reason}", super::ERROR_PREFIX);
            if !partial.exporting
                && let Err(error) = partial.write_failure(&command, &reason)
            {
                let _ = writeln!(err, "reshiki: could not save the failed search: {error}");
            }
            Ok(false)
        }
        result => result,
    };
    if result.is_ok()
        && let Some(warning) = partial.scf.summary().temperature_warning()
    {
        let _ = writeln!(err, "reshiki: {warning}");
    }
    result
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
fn run_search(
    command: &mut Ts,
    partial: &mut output::PartialRun,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<bool, CliError> {
    let (source_report, reactant, product, ts_guess) =
        match source::load(command).map_err(CliError::Failed)? {
            Some(source::Loaded {
                report,
                geometries: [reactant, product, ts],
            }) => (report, Some(reactant), Some(product), Some(ts)),
            None => {
                let (reactant, product) = geometry::load(command).map_err(CliError::Failed)?;
                let ts = command
                    .ts
                    .as_deref()
                    .map(geometry::endpoint)
                    .transpose()
                    .map_err(CliError::Failed)?;
                (None, reactant, product, ts)
            }
        };
    let command = &*command;
    if command.from.is_some() && source_report.is_none() {
        let _ = writeln!(
            err,
            "The source directory has no report.json; using its XYZ files as geometry seeds only. No prior method, verification or barrier is assumed. Charge and unpaired electrons use --charge/--uhf or their defaults."
        );
    }
    let start = reactant
        .as_ref()
        .or(product.as_ref())
        .ok_or_else(|| CliError::Failed("no XYZ endpoint".into()))?;
    partial.numbers.clone_from(&start.numbers);
    partial.save_endpoints(
        [reactant.as_ref().map(bohr), product.as_ref().map(bohr)],
        [false; 2],
    );
    if let Some(guess) = &ts_guess {
        geometry::check_sequence(&start.numbers, &guess.numbers).map_err(CliError::Failed)?;
    }
    let masses: Vec<_> = start
        .numbers
        .iter()
        .map(|&z| {
            crate::chemistry::ELEMENTS
                .get(usize::from(z))
                .map(|element| element.average_mass_amu())
                .ok_or_else(|| CliError::Failed(format!("unknown element Z={z}")))
        })
        .collect::<Result<_, _>>()?;
    let executable = std::env::current_exe().map_err(|error| {
        CliError::Failed(format!("cannot locate the xTB worker executable: {error}"))
    })?;
    let limits = Limits::for_trajectory(command.threads_per_worker(), command.images * 100);
    let mlip = (command.method == reshiki_xtb_worker::protocol::Method::Mlip)
        .then(|| super::simulate::mlip_open(command.method_key(), command.device))
        .transpose()
        .map_err(CliError::Failed)?;
    let open = Open {
        numbers: start.numbers.clone(),
        positions: start.positions.clone(),
        units: Units::Angstrom,
        charge: command.charge,
        uhf: command.uhf,
        method: command.target_method(),
        conventions: Conventions::Axtb,
        solvent: command.solvent(),
        scf: command.ts_scf().unwrap_or_default(),
        gfnff: None,
        mlip,
        threads: command.threads_per_worker(),
        heap_bytes: limits.heap_bytes,
    };
    let started = Instant::now();
    let result = (|| {
        partial.enter("worker");
        let (first, engine, uhf) =
            Worker::start(executable.clone(), open.clone(), limits, Cancel::default())
                .map_err(failed)?;
        let mut workers = vec![first];
        for _ in 1..if command.refine.is_some() {
            1
        } else {
            command.workers
        } {
            let (worker, _, _) =
                Worker::start(executable.clone(), open.clone(), limits, Cancel::default())
                    .map_err(failed)?;
            workers.push(worker);
        }
        for worker in &mut workers {
            worker.trace_scf(&partial.scf);
        }
        let first = workers
            .first_mut()
            .ok_or_else(|| CliError::Failed("no calculation worker".into()))?;
        let Endpoints {
            reactant,
            mut product,
            reactive_start,
            relaxed,
        } = match (&reactant, &product) {
            (Some(r), Some(p)) => Endpoints {
                reactant: bohr(r),
                product: bohr(p),
                reactive_start: None,
                relaxed: [false; 2],
            },
            (_, from_product) => {
                partial.enter("endpoint_build");
                build_endpoint(first, start, command, from_product.is_some(), err)?
            }
        };
        partial.save_endpoints([Some(reactant.clone()), Some(product.clone())], relaxed);
        let moving_hydrogens = if command.remap_hydrogens {
            let moved = geometry::remap(&open.numbers, &reactant, &mut product)
                .map_err(CliError::Failed)?;
            partial.save_endpoints([Some(reactant.clone()), Some(product.clone())], relaxed);
            review_hydrogens(&moved, &open.numbers, err);
            moved
        } else {
            Vec::new()
        };
        let options = TsOptions {
            images: command.images,
            optimize_endpoints: !command.keep_endpoints,
            preserve_endpoint_identity: command.target_method()
                == reshiki_xtb_worker::protocol::Method::Gxtb,
            ..TsOptions::default()
        };
        let search = Search {
            numbers: &open.numbers,
            masses_amu: &masses,
            reactant: &reactant,
            product: &product,
            options: &options,
        };
        let mut progress = Progress::default();
        let save_partial = command.out_dir.is_some() || command.json.is_some();
        let mut observe = |event: Event<'_>| {
            partial.observe(event, save_partial);
            progress.show(event, err)
        };
        // Check the same-method worker spectrum before IRC, so a failed
        // independent check cannot launch a connectivity claim.
        let verify = |worker: &mut Worker, positions: &[f64], engine_count| {
            let analysis = worker
                .check_hessian(positions, &masses)
                .map_err(|error| ts::TsError::from(error).to_string());
            let agrees = analysis.as_ref().is_ok_and(|analysis| {
                engine_count == 1
                    && analysis
                        .frequencies_cm1
                        .iter()
                        .filter(|&&frequency| frequency < -ts::IMAGINARY_CM1)
                        .count()
                        == 1
            });
            Ok((agrees, analysis))
        };
        let result = if let Some(guess) = &ts_guess {
            ts::refine_with_verification(
                workers
                    .first_mut()
                    .ok_or_else(|| CliError::Failed("no calculation worker".into()))?,
                &search,
                &bohr(guess),
                &mut observe,
                verify,
            )
        } else {
            ts::search_with_verification(
                &mut workers,
                &search,
                &mut observe,
                || ControlFlow::Continue(()),
                verify,
            )
        };
        let (report, worker_check) =
            result.map_err(|error| partial.search_error(command, error))?;
        let path_temperatures_k = partial.path_temperatures(report.path.len());
        Ok::<_, CliError>(output::Summary {
            command,
            numbers: &open.numbers,
            masses: &masses,
            report,
            engine,
            mlip: workers.first().and_then(|w| w.mlip.clone()),
            uhf,
            worker_check,
            iterations: progress.iterations,
            steps: progress.steps,
            evaluations: workers.iter().map(|worker| worker.gradients).sum(),
            seconds: 0.,
            moving_hydrogens,
            reactive_start,
            source_report: source_report.as_ref(),
            scf: partial.scf.summary(),
            endpoints_relaxed: partial.endpoints_relaxed(),
            path_temperatures_k,
        })
    })();
    let mut summary = match result {
        Ok(summary) => summary,
        Err(error) => {
            if let Some(source) = &source_report {
                output::write_retained(source, command, out)?;
                let _ = writeln!(
                    err,
                    "g-xTB refinement failed; the verified GFN2-xTB result is retained in the source directory"
                );
            }
            return Err(error);
        }
    };
    summary.seconds = started.elapsed().as_secs_f64();
    partial.exporting = true;
    finish(&summary, out, err)
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
fn finish(
    summary: &output::Summary<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<bool, CliError> {
    summary.write_table(out)?;
    summary.write_files().map_err(CliError::Failed)?;
    let failure = summary.failure_reason();
    if let Some(reason) = &failure {
        out.flush().map_err(CliError::Stdout)?;
        let _ = writeln!(err, "reshiki: {reason}");
        if let Some(warning) = summary.scf.verification_warning()
            && warning != *reason
        {
            let _ = writeln!(err, "reshiki: {warning}");
        }
    }
    for diagnostic in &summary.report.saddle_diagnostics {
        let _ = writeln!(err, "Saddle refinement: {diagnostic}");
    }
    Ok(failure.is_none())
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
fn failed(error: impl Into<ts::TsError>) -> CliError {
    CliError::Failed(error.into().to_string())
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
fn bohr(geometry: &Geometry) -> Vec<f64> {
    geometry
        .positions
        .as_flattened()
        .iter()
        .map(|x| x / ANGSTROM_PER_BOHR)
        .collect()
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
struct Endpoints {
    reactant: Vec<f64>,
    product: Vec<f64>,
    reactive_start: Option<ts::ReactiveStart>,
    relaxed: [bool; 2],
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
fn build_endpoint(
    worker: &mut Worker,
    start: &Geometry,
    command: &Ts,
    from_product: bool,
    err: &mut dyn Write,
) -> Result<Endpoints, CliError> {
    let indices = |pairs: &[(usize, usize)]| {
        pairs
            .iter()
            .map(|&(i, j)| (i - 1, j - 1))
            .collect::<Vec<_>>()
    };
    let form = indices(&command.form);
    let break_ = indices(&command.break_);
    let (name, form, break_) = if from_product {
        ("reactant", &break_, &form)
    } else {
        ("product", &form, &break_)
    };
    let _ = writeln!(err, "Building the {name} endpoint");
    let start_xyz = bohr(start);
    let (start_xyz, reactive_start) = if command.keep_endpoints {
        (start_xyz, None)
    } else {
        ts::prepare_reactive_start(worker, &start.numbers, &start_xyz, form, break_, |_, _| {
            ControlFlow::Continue(())
        })
        .map_err(failed)?
    };
    if let Some(fold) = &reactive_start {
        let detail = fold.description(|i| {
            format!(
                "{}{}",
                start.numbers.get(i).copied().map_or("?", geometry::symbol),
                i + 1
            )
        });
        let _ = writeln!(err, "Folded the starting conformer: {detail}");
    }
    let (built, matched) =
        ts::build_endpoint(worker, &start.numbers, &start_xyz, form, break_, |_, _| {
            ControlFlow::Continue(())
        })
        .map_err(failed)?;
    if !matched {
        return Err(CliError::Failed(format!(
            "the constructed {name} does not match the requested bond changes"
        )));
    }
    let (reactant, product) = if from_product {
        (built.positions, start_xyz)
    } else {
        (start_xyz, built.positions)
    };
    let start_relaxed = reactive_start.is_some();
    Ok(Endpoints {
        reactant,
        product,
        reactive_start,
        relaxed: [
            from_product || start_relaxed,
            !from_product || start_relaxed,
        ],
    })
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
fn review_hydrogens(moved: &[geometry::MovingHydrogen], numbers: &[u8], err: &mut dyn Write) {
    if moved.is_empty() {
        let _ = writeln!(err, "Moving hydrogens: none");
        return;
    }
    let label = |index: usize| {
        let element = numbers
            .get(index - 1)
            .copied()
            .map_or("?", geometry::symbol);
        format!("{element}{index}")
    };
    let _ = writeln!(err, "Moving hydrogens:");
    for change in moved {
        let from = label(change.reactant_heavy_atom);
        let to = label(change.product_heavy_atom);
        let _ = writeln!(err, "  H{}: {from} → {to}", change.hydrogen);
    }
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
struct Progress {
    iterations: usize,
    steps: usize,
    trace: bool,
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
fn trace_enabled(value: Option<&str>) -> bool {
    matches!(value, Some("1" | "true"))
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
impl Default for Progress {
    fn default() -> Self {
        Self {
            iterations: 0,
            steps: 0,
            trace: trace_enabled(std::env::var("RESHIKI_TS_TRACE").as_deref().ok()),
        }
    }
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
impl Progress {
    fn show(&mut self, event: Event, err: &mut dyn Write) -> ControlFlow<()> {
        match event {
            Event::Stage(stage) => {
                let label = match stage {
                    Stage::Endpoints => "Preparing endpoints",
                    Stage::Interpolation => "Interpolating the path",
                    Stage::Neb => "Running climbing-image NEB",
                    Stage::Saddle => "Refining the saddle",
                    Stage::Frequencies => "Analyzing TS frequencies",
                    Stage::Irc => "Tracing both IRC branches",
                };
                let _ = writeln!(err, "{label}");
            }
            Event::Neb {
                iteration,
                max_force,
                climbing,
                energies,
                ..
            } => {
                if self.trace {
                    let peak = energies.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    let climbing_energy = climbing
                        .and_then(|index| energies.get(index))
                        .map_or_else(|| "pending".into(), |value| format!("{value:.12}"));
                    let _ = writeln!(
                        err,
                        "NEB trace: iteration={iteration} band_peak_energy={peak:.12} climbing_image_energy={climbing_energy}"
                    );
                }
                if iteration > 0 && iteration.is_multiple_of(10) {
                    let climbing =
                        climbing.map_or_else(|| "pending".into(), |image| (image + 1).to_string());
                    let _ = writeln!(
                        err,
                        "NEB {iteration}: max force {max_force:.4} Eh/bohr, climbing image {climbing}"
                    );
                }
                self.iterations = iteration;
            }
            Event::Saddle {
                step,
                energy,
                max_gradient,
                rms_gradient,
                eigenvalue,
                overlap,
                radius,
                mode_displacement,
                exact,
            } => {
                if self.trace {
                    let displacement = mode_displacement
                        .map_or_else(|| "unchecked".into(), |value| format!("{value:.8e}"));
                    let _ = writeln!(
                        err,
                        "Saddle metrics: step={step} energy={energy:.12} max_gradient={max_gradient:.8e} rms_gradient={rms_gradient:.8e} eigenvalue={eigenvalue:.8e} overlap={overlap:.6} radius={radius:.8} mode_displacement={displacement} exact={exact}"
                    );
                }
                if step > self.steps && step.is_multiple_of(10) {
                    let _ = writeln!(err, "Saddle {step}: max gradient {max_gradient:.4} Eh/bohr");
                }
                self.steps = step;
            }
            Event::SaddleTrial {
                energy,
                max_gradient,
                rms_gradient,
                length,
                energy_ratio,
                force_ratio,
                decision,
                ..
            } => {
                if self.trace {
                    let _ = writeln!(
                        err,
                        "Saddle trial: energy={energy:.12} max_gradient={max_gradient:.8e} rms_gradient={rms_gradient:.8e} length={length:.8} energy_ratio={energy_ratio:.6} force_ratio={force_ratio:.6} decision={decision}"
                    );
                }
            }
            Event::SaddleStatus(status) => {
                if self.trace {
                    let _ = writeln!(err, "Saddle status: {status}");
                }
            }
            Event::Endpoint { .. }
            | Event::PreparedEndpoint { .. }
            | Event::Band { .. }
            | Event::Irc { .. } => {}
        }
        ControlFlow::Continue(())
    }
}
