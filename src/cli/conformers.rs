//! Search and export conformers using the desktop calculation pipeline.

use super::{
    WARNING_PREFIX,
    args::Conformers,
    host::{CliError, Session},
    io,
};
use crate::calculation_result::{CalcTask, JobConfig, job_for_frame};
use reshiki_xtb_jobs::{
    conformers::{self, KCAL_PER_HARTREE, RequestError},
    method,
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

    let mut session = Session::new();
    let (text, format) = session.text(input)?;
    if format == "mol"
        && let Some(end) = text.lines().position(|line| line.trim_end() == "$$$$")
        && text
            .lines()
            .skip(end + 1)
            .any(|line| !line.trim().is_empty())
    {
        return Err(CliError::Usage(
            "Conformer search needs one molecule. The file has multiple SDF records".into(),
        ));
    }
    let handle = session.import_text(text, format, err).await?;
    let doc = session.document(handle)?;
    drop(session);
    let seed = request.config.seed;
    let ensemble = tokio::task::spawn_blocking(move || {
        request.run(
            Arc::unwrap_or_clone(doc),
            None,
            &Cancel::default(),
            |frame, uhf, method| {
                let config = JobConfig {
                    task: CalcTask::Conformers,
                    method,
                    charge: frame.charge,
                    unpaired: uhf,
                    solvent: None,
                    xtb68: false,
                    accuracy: None,
                    temperature_k: None,
                    max_iterations: None,
                    threads,
                    tight: false,
                    fixed: Vec::new(),
                };
                let mut job = job_for_frame(&config, frame, vec![]);
                job.solvent = solvent.map(|mut solvent| {
                    solvent.correction = method::solvent_correction(method);
                    solvent
                });
                job
            },
        )
    })
    .await
    .map_err(|error| CliError::Failed(format!("conformer search failed: {error}")))?
    .map_err(|error| match error {
        RequestError::Invalid(message) => CliError::Usage(message),
        RequestError::Calculation(failure) => CliError::Failed(failure.to_string()),
        RequestError::Export(message) => CliError::Failed(message),
    })?;
    let xyz = conformers::xyz(Some(&ensemble.path), &ensemble.title).map_err(CliError::Failed)?;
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
