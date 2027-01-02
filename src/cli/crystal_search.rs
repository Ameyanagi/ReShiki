//! Run from a fresh directory so an interrupted search never overwrites a prior run.
use super::{args::CrystalSearch, host::CliError, simulate};
use reshiki_xtb_jobs::{
    Failure,
    search::{self, Composition, Options},
};
use reshiki_xtb_worker::client::Cancel;
use std::{fs, io::Write};

pub(super) fn run(
    command: CrystalSearch,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), CliError> {
    let composition = match (&command.formula, &command.elements) {
        (Some(formula), None) => Composition::fixed(formula, &command.formula_units),
        (None, Some(elements)) => Composition::binary(elements, command.max_atoms),
        _ => {
            return Err(CliError::Usage(
                "choose either --formula or --elements".into(),
            ));
        }
    }
    .map_err(CliError::Usage)?;
    let model = simulate::mlip_open(command.model, command.device).map_err(CliError::Failed)?;
    let options = Options {
        population: command.population,
        max_relaxations_per_size: command.max_relaxations_per_size,
        steps: command.steps,
        seed: command.seed,
        random_only: command.random_only,
    };
    let dir = command.output;
    let failed = |e: std::io::Error| CliError::Failed(e.to_string());
    fs::create_dir(&dir).map_err(|e| {
        CliError::Failed(format!(
            "cannot create new output directory {}: {e}",
            dir.display()
        ))
    })?;
    let mut journal = fs::File::create_new(dir.join("attempts.jsonl")).map_err(failed)?;
    let exe = std::env::current_exe().map_err(failed)?;
    let total = composition.sizes() * options.max_relaxations_per_size;
    let report = search::run(
        &exe,
        composition,
        model,
        options,
        &Cancel::default(),
        |attempt| {
            let line = serde_json::to_string(attempt).map_err(|e| Failure::Other(e.to_string()))?;
            writeln!(journal, "{line}").map_err(|e| Failure::Other(e.to_string()))?;
            let _ = writeln!(
                err,
                "[{}/{}] {} {} ({} evaluations)",
                attempt.id, total, attempt.operator, attempt.status, attempt.evaluations
            );
            Ok(())
        },
    )
    .map_err(|e| CliError::Failed(e.to_string()))?;
    for candidate in &report.candidates {
        let file = dir.join(format!("candidate-{}.extxyz", candidate.id));
        let mut frame = Vec::new();
        simulate::write_candidate(&mut frame, candidate).map_err(failed)?;
        fs::File::create_new(file)
            .and_then(|mut f| f.write_all(&frame))
            .map_err(failed)?;
    }
    for warning in &report.warnings {
        let _ = writeln!(err, "reshiki: warning: {warning}");
    }
    let json = serde_json::to_vec(&report).map_err(|e| CliError::Failed(e.to_string()))?;
    fs::File::create_new(dir.join("result.json"))
        .and_then(|mut f| f.write_all(&json))
        .map_err(failed)?;
    out.write_all(&json)
        .and_then(|()| writeln!(out))
        .map_err(CliError::Stdout)?;
    if report.candidates.is_empty() {
        return Err(CliError::Failed(
            "no converged crystals. See attempts.jsonl".into(),
        ));
    }
    Ok(())
}
