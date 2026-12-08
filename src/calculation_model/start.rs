//! Blocking start geometry for a calculation on one molecule.
use super::{
    CalculationModel, refine,
    stages::{self, Build, Decision, Failure, Generated, LaunchError},
};
use crate::{
    document::Document,
    geometry::{Client, Optimized},
    models3d::Display,
    qcdata::XtbMethod,
    science::{self, Launch, ScienceError},
};
use reshiki_xtb_jobs::run;
use reshiki_xtb_worker::client::Cancel;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

pub struct Start {
    pub launch: Launch,
    pub staged: Option<CalculationModel>,
    /// Informational notes from the starting model, for the CLI to print.
    pub notes: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(transparent)]
    Launch(#[from] LaunchError),
    #[error("xTB not started · {0}")]
    Build(#[from] Failure),
    #[error("xTB not started · {0}")]
    Source(&'static str),
    #[error("Canceled")]
    Canceled,
}

pub enum Progress {
    Generating,
    Refining(XtbMethod),
    Optimizer(run::Event),
}

fn executable() -> std::io::Result<PathBuf> {
    #[cfg(test)]
    if let Some(path) = std::env::var_os("RESHIKI_NAMING_HELPER") {
        return Ok(path.into());
    }
    std::env::current_exe()
}

fn check_cancel(cancel: &Cancel) -> Result<(), StartError> {
    if cancel.is_cancelled() {
        Err(StartError::Canceled)
    } else {
        Ok(())
    }
}

fn generate(build: &Build, client: &Client, cancel: &Cancel) -> Result<Optimized, StartError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Failure::other)?;
    let result = runtime.block_on(async {
        let canceled = async {
            while !cancel.is_cancelled() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        tokio::select! {
            biased;
            () = canceled => Err(StartError::Canceled),
            result = build.generate(client) => result.map_err(|error| Failure::other(error).into()),
        }
    });
    check_cancel(cancel)?;
    result
}

/// Run on a blocking thread. Dropping a pending geometry request stops its worker.
///
/// An explicit spin is used as supplied. Otherwise, start from the drawing's
/// spin and correct its parity against the newly built model.
pub fn start(
    doc: &Document,
    atoms: &[u64],
    charge: i32,
    spin: Option<u32>,
    threads: u32,
    cancel: &Cancel,
    mut progress: impl FnMut(Progress),
) -> Result<Start, StartError> {
    let atom = *atoms
        .first()
        .ok_or(LaunchError::Science(ScienceError::Gone))?;
    let initial_spin = spin.unwrap_or_else(|| science::drawn_state(doc, atom).1 - 1);
    let mut staged: Option<CalculationModel> = None;
    loop {
        check_cancel(cancel)?;
        let unpaired = if spin.is_none()
            && let Some(points) = staged.as_ref().and_then(|staged| staged.model.points(doc))
        {
            let numbers: Vec<_> = points
                .into_iter()
                .filter_map(|(symbol, _)| {
                    crate::chemistry::ELEMENTS
                        .iter()
                        .position(|element| element.symbol == symbol)
                        .and_then(|index| u8::try_from(index).ok())
                })
                .collect();
            refine::unpaired_electrons(&numbers, charge, initial_spin)
        } else {
            initial_spin
        };
        match stages::decide(doc, atoms, charge, unpaired, false, staged.as_ref(), false)? {
            Decision::Ready(launch) => {
                let mut notes = stages::build_notes(doc, &launch, staged.as_ref()).to_vec();
                if unpaired != initial_spin {
                    notes.push(refine::spin_note(unpaired));
                }
                check_cancel(cancel)?;
                return Ok(Start {
                    launch,
                    staged,
                    notes,
                });
            }
            Decision::Unavailable(reason) => return Err(LaunchError::Science(reason).into()),
            Decision::Cluster(model) => staged = Some(*model),
            Decision::Generate(settings) => {
                let (ids, _) = stages::source(doc, atoms.to_vec(), Display::Both, settings)
                    .map_err(StartError::Source)?
                    .ok_or(StartError::Source(
                        "The 3D model is out of date; update it first",
                    ))?;
                let build = Build::prepare(doc, &ids, settings)?;
                progress(Progress::Generating);
                let exe = executable().map_err(Failure::other)?;
                let client =
                    Client::new(exe.clone(), Default::default()).map_err(Failure::other)?;
                let optimized = generate(&build, &client, cancel)?;
                let (mut model, note) = match build.generated(doc, &optimized)? {
                    Generated::Model(model) => (model, None),
                    Generated::Refine(None) => return Err(Failure::no_atoms_to_refine().into()),
                    Generated::Refine(Some(refinement)) => {
                        progress(Progress::Refining(refinement.method()));
                        let started = Instant::now();
                        let result = run::run(&exe, refinement.job(threads), cancel, |event| {
                            progress(Progress::Optimizer(event))
                        });
                        check_cancel(cancel)?;
                        let refined = refinement
                            .finish(
                                doc,
                                &build.prepared,
                                build.rough.as_ref(),
                                result.as_ref(),
                                started,
                            )
                            .map_err(|rejected| Failure {
                                atom: Some(rejected.atom),
                                message: rejected.message,
                            })?;
                        (refined.model, Some(refined.note))
                    }
                };
                build.finish(&mut model, optimized.force_field, note);
                staged = Some(build.stage(doc, model));
            }
        }
    }
}

#[cfg(test)]
mod tests;
