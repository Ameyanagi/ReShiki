//! Search and export conformers using the desktop calculation pipeline.

use super::{
    WARNING_PREFIX,
    args::{Conformers, Source},
    host::{CliError, Session},
    io,
};
use crate::calculation_result::{CalcTask, JobConfig, job_for_frame};
use crate::{calculation_model, geometry::Client, reactions::review, science};
use reshiki_xtb_jobs::{
    Failure,
    conformers::{self, KCAL_PER_HARTREE, RequestError, Search},
};
use reshiki_xtb_worker::client::Cancel;
use serde_json::{Value, json};
use std::{fs, io::Write, path::Path, sync::Arc};

pub(super) async fn run(
    command: Conformers,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), CliError> {
    let Conformers {
        input,
        request,
        solvent,
        threads,
        output,
        json,
        force,
    } = command;
    let mut previous = None;
    for path in std::iter::once(&output).chain(&json) {
        if !force && fs::symlink_metadata(path).is_ok() {
            return Err(CliError::Usage(format!(
                "{} exists; pass --force to replace",
                path.display()
            )));
        }
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let destination = fs::canonicalize(parent)
            .map_err(|error| CliError::Failed(format!("cannot write {}: {error}", path.display())))?
            .join(
                path.file_name()
                    .ok_or_else(|| CliError::Usage("an output path must name a file".into()))?,
            );
        if previous.as_ref() == Some(&destination) {
            return Err(CliError::Usage("-o and --json need different files".into()));
        }
        previous = Some(destination);
    }

    let stem = match &input.source {
        Source::File(path) => path
            .extension()
            .and_then(|ext| ext.to_str())
            .filter(|ext| {
                ["rsk", "cdxml", "cdx", "mol"]
                    .iter()
                    .any(|kept| ext.eq_ignore_ascii_case(kept))
            })
            .and_then(|_| path.file_stem())
            .map(|stem| stem.to_string_lossy().into_owned()),
        _ => None,
    };
    let mut session = Session::new();
    let (text, format) = session.text(input)?;
    if matches!(format.as_str(), "mol" | "auto")
        && let Some(end) = text.lines().position(|line| line.trim_end() == "$$$$")
        && text
            .lines()
            .skip(end + 1)
            .any(|line| !line.trim().is_empty())
    {
        return Err(CliError::Failed(
            "Conformer search needs one molecule. The file has multiple SDF records".into(),
        ));
    }
    let handle = session.import_text(text, format, err).await?;
    let doc = session.document(handle)?;
    drop(session);
    let seed = request.config.seed;
    let (ensemble, title) = tokio::task::spawn_blocking(move || {
        let mut doc = Arc::unwrap_or_clone(doc);
        let (atom, ids) = request.component(&doc).map_err(request_error)?;
        let failed = |error: &dyn std::fmt::Display| CliError::Failed(error.to_string());
        request
            .config
            .check_atoms(ids.len())
            .map_err(|error| failed(&error))?;
        let (drawn_charge, drawn_multiplicity) = science::drawn_state(&doc, atom);
        let charge = request.charge.unwrap_or(drawn_charge);
        // Refuse an open shell for GFN-FF before building the model, like the desktop.
        let method = request.config.minimizer.effective_method(request.method);
        let unpaired = request.uhf.unwrap_or(drawn_multiplicity - 1);
        if !reshiki_xtb_jobs::method::accepts_spin(method, unpaired) {
            let protons: i64 = review::counts(&doc, &ids)
                .map_err(CliError::Failed)?
                .iter()
                .map(|(&(element, _), &count)| i64::from(element) * count)
                .sum();
            return Err(closed_shell((protons - i64::from(charge)) % 2 != 0));
        }
        let cancel = Cancel::default();
        let start =
            calculation_model::start(&doc, &ids, charge, request.uhf, threads, &cancel, |_| {})
                .map_err(|error| failed(&error))?;
        let launch = start.launch;
        let frame = &launch.frame;
        request
            .config
            .check_atoms(frame.numbers.len())
            .map_err(|error| failed(&error))?;
        if let Some(staged) = start.staged {
            staged.apply(&mut doc);
        }
        let config = JobConfig {
            task: CalcTask::Conformers,
            method: request.config.minimizer.effective_method(request.method),
            charge,
            unpaired: frame.multiplicity - 1,
            solvent: None,
            xtb68: false,
            accuracy: None,
            temperature_k: None,
            max_iterations: None,
            threads,
            tight: false,
            fixed: Vec::new(),
            mlip_model: None,
            mlip_electronic: crate::calculation_result::MlipElectronicOverride::FollowPreference,
        };
        let mut job = job_for_frame(&config, frame, vec![]);
        job.solvent = solvent;
        let search = Search::from_launch(
            &doc,
            &ids,
            &launch,
            request.config.clone(),
            job,
            Client::default(),
            None,
        )
        .map_err(|error| match error {
            // Launch already checked that multiplicity agrees with the electron count.
            Failure::Other(message) if message == conformers::CLOSED_SHELL => {
                closed_shell(frame.multiplicity.is_multiple_of(2))
            }
            error => failed(&error),
        })?;
        let (title, _) = conformers::export_name(&doc, &ids, stem, &frame.numbers);
        let mut ensemble = request
            .run_search(&doc, &launch, search, &cancel)
            .map_err(request_error)?;
        ensemble.notes.extend(start.notes);
        Ok::<_, CliError>((ensemble, title))
    })
    .await
    .map_err(|error| CliError::Failed(format!("conformer search failed: {error}")))??;
    let xyz = conformers::xyz(Some(&ensemble.path), &title).map_err(CliError::Failed)?;
    let report = json.map(|path| {
        let mut report = ensemble.report(&xyz);
        report.insert("seed".into(), json!(seed));
        report.insert("version".into(), json!(crate::updates::CURRENT_VERSION));
        (path, Value::Object(report).to_string())
    });
    for note in &ensemble.notes {
        let _ = writeln!(err, "{WARNING_PREFIX}{note}");
    }
    io::write_output(&output, xyz.as_bytes(), force).map_err(CliError::Failed)?;
    if let Some((path, report)) = report {
        io::write_output(&path, report.as_bytes(), force).map_err(CliError::Failed)?;
    }
    let energies = &ensemble.path.energies_hartree;
    let count = energies.len();
    let unit = if count == 1 {
        "conformer"
    } else {
        "conformers"
    };
    let lowest = energies.iter().copied().fold(f64::INFINITY, f64::min);
    let highest = energies.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let range = (highest - lowest) * KCAL_PER_HARTREE;
    writeln!(
        out,
        "{}\n{count} {unit} written · lowest E {lowest:.10} Eh · ΔE 0.00–{range:.2} kcal/mol",
        ensemble.method,
    )
    .map_err(CliError::Stdout)
}

fn closed_shell(odd_electrons: bool) -> CliError {
    let detail = if odd_electrons {
        "The molecule has an odd electron count, so GFN-FF cannot run it"
    } else {
        "Pass --uhf 0"
    };
    CliError::Failed(format!("{}. {detail}", conformers::CLOSED_SHELL))
}

fn request_error(error: RequestError) -> CliError {
    match error {
        RequestError::Selection(message) => CliError::Usage(message),
        RequestError::OpenShell => CliError::Failed(conformers::CLOSED_SHELL.into()),
        RequestError::Calculation(failure) => CliError::Failed(failure.to_string()),
        RequestError::Invalid(message) | RequestError::Export(message) => CliError::Failed(message),
    }
}
