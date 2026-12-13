//! Build ordinary xTB worker jobs and turn their reports into stored results.

use super::{CalcTask, JobConfig};
use crate::qcdata::{self, CalcResult, Frame};
use crate::science::{Launch, isotope_masses};
use reshiki_xtb_jobs::run::{Job, Report, optimizer_provenance};
use std::sync::Arc;

/// Prepare the launch frame for vibrational analysis and build its worker request.
pub fn job(config: &JobConfig, launch: &mut Launch) -> Job {
    // The vibrational analysis needs the masses of isotope-labelled atoms;
    // the stored frame keeps them, so a recompute uses the same ones.
    if config.task.frequencies()
        && launch.frame.masses_amu.is_empty()
        && let Some(masses) = isotope_masses(&launch.frame)
    {
        launch.frame = Arc::new(Frame {
            masses_amu: masses,
            ..(*launch.frame).clone()
        });
    }
    let fixed = fixed_indices(&launch.atoms, &config.fixed).collect();
    job_for_frame(config, &launch.frame, fixed)
}

/// The worker job for `config` on `frame`, holding frame atoms `fixed`.
pub fn job_for_frame(config: &JobConfig, frame: &Frame, fixed: Vec<usize>) -> Job {
    use reshiki_xtb_jobs::{method, run::worker_method};
    use reshiki_xtb_worker::protocol::{Conventions, ScfSettings, SolventModel};

    let isotope_labels = if frame.masses_amu.is_empty() {
        Vec::new()
    } else {
        frame
            .numbers
            .iter()
            .enumerate()
            .map(|(index, &number)| {
                u32::from(number) * 1000
                    + u32::from(frame.isotopes.get(index).copied().unwrap_or(0))
            })
            .collect()
    };
    Job {
        optimize: config.task.optimizes(),
        frequencies: config.task.frequencies(),
        masses: (!frame.masses_amu.is_empty()).then(|| frame.masses_amu.clone()),
        isotope_labels,
        numbers: frame.numbers.clone(),
        positions: frame.positions_angstrom.clone(),
        charge: config.charge,
        uhf: config.unpaired,
        method: worker_method(config.method),
        conventions: if config.xtb68 {
            Conventions::Xtb68
        } else {
            Conventions::Axtb
        },
        scf: ScfSettings {
            accuracy: config.accuracy,
            electronic_temperature_k: config.temperature_k,
            max_iterations: config.max_iterations,
            retries: vec![],
        },
        solvent: config
            .solvent
            .map(|name| method::solvent(SolventModel::Alpb, name)),
        threads: config.threads,
        fixed,
        tight: config.tight,
        topology: None,
        mlip: None,
        max_steps: None,
        properties: None,
        thermo: Default::default(),
    }
}

fn fixed_indices(atoms: &[Option<u64>], fixed: &[u64]) -> impl Iterator<Item = usize> {
    atoms
        .iter()
        .enumerate()
        .filter_map(move |(index, id)| id.is_some_and(|id| fixed.contains(&id)).then_some(index))
}

/// Timing and retention supplied by the caller for a completed run.
#[derive(Default)]
pub struct ReportMetadata {
    pub seconds: f64,
    pub finished: Option<String>,
    pub keep_full: bool,
}

/// Result and new frames to pass to calculation storage.
pub struct ConvertedReport {
    pub result: CalcResult,
    pub frames: Vec<Frame>,
}

/// Convert a worker report at the launch's frame order. Ask for the finish
/// stamp after converting the engine data, as part of completing the result.
pub fn from_report(
    config: &JobConfig,
    launch: &Launch,
    report: &Report,
    metadata: impl FnOnce() -> ReportMetadata,
) -> Result<ConvertedReport, qcdata::Error> {
    let input = launch.frame.hash();
    let optimized = config.task.optimizes();
    let frames = if optimized {
        vec![Frame {
            positions_angstrom: report.positions.clone(),
            ..(*launch.frame).clone()
        }]
    } else {
        vec![]
    };
    let frame = frames.first().unwrap_or(&launch.frame);
    let task = match config.task {
        CalcTask::Energy => qcdata::Task::Energy,
        CalcTask::Optimize | CalcTask::OptFreq => qcdata::Task::Optimize,
        CalcTask::Frequencies => qcdata::Task::Hessian,
        CalcTask::Conformers => qcdata::Task::Conformers,
    };
    let gfnff_reference = (config.method == qcdata::XtbMethod::GfnFf).then_some(input);
    let mut result =
        report
            .computed
            .to_calc_result(frame, task, &report.engine, gfnff_reference)?;
    if optimized {
        result.provenance.method = Some(optimizer_provenance(
            result.provenance.method.as_deref().unwrap_or("xTB"),
            &report.optimizers,
        ));
    }
    if let qcdata::Settings::Xtb(settings) = &mut result.settings {
        settings.threads = Some(config.threads);
        settings.convergence = optimized.then_some(if config.tight || config.task.frequencies() {
            qcdata::Convergence::Tight
        } else {
            qcdata::Convergence::Normal
        });
        settings.fixed_atoms = fixed_indices(&launch.atoms, &config.fixed)
            .map(|index| index as u32)
            .collect();
    }
    let metadata = metadata();
    result.run = Some(qcdata::RunSummary {
        seconds: metadata.seconds,
        scf_iterations: report
            .evaluations
            .iter()
            .map(|evaluation| evaluation.scf_iterations as u32)
            .collect(),
        finished: metadata.finished,
        search: None,
        transition_state: None,
    });
    let status = if report.converged {
        qcdata::Status::Converged
    } else {
        qcdata::Status::NotConverged {
            reason: format!("Stopped after {} steps", report.steps),
        }
    };
    let trajectory = optimized.then(|| qcdata::Trajectory {
        numbers: launch.frame.numbers.clone(),
        isotopes: launch.frame.isotopes.clone(),
        masses_amu: launch.frame.masses_amu.clone(),
        charge: launch.frame.charge,
        multiplicity: launch.frame.multiplicity,
        // Keep the energy trace and the exact final frame even when the
        // complete coordinate history is too large for a stored trajectory.
        positions_angstrom: if report.path.len() / 3 > qcdata::MAX_TRAJECTORY_ATOMS {
            Vec::new()
        } else {
            report.path.clone()
        },
        energies_hartree: report.energies.clone(),
        labels: vec![],
        minimizer_energies_hartree: vec![],
        cluster_sizes: vec![],
        rmsd_to_best_angstrom: vec![],
    });
    result.input_frame = optimized.then_some(input);
    result.status = status;
    result.trajectory = trajectory;
    result.keep_full = metadata.keep_full;
    Ok(ConvertedReport { result, frames })
}
