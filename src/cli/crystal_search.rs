//! Run from a fresh directory so an interrupted search never overwrites a prior run.
use super::{args::CrystalSearch, host::CliError, simulate};
use reshiki_xtb_jobs::{
    Failure,
    search::{self, Composition, Options, Report, SearchModel},
};
use reshiki_xtb_worker::{client::Cancel, protocol::MlipDevice};
use std::{fs, io::Write, path::Path};

pub(super) fn run(
    command: CrystalSearch,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), CliError> {
    let mut composition = match (&command.formula, &command.elements) {
        (Some(formula), None) => Composition::fixed(formula, &command.formula_units),
        (None, Some(elements)) => Composition::variable(elements, command.max_atoms),
        _ => {
            return Err(CliError::Usage(
                "choose either --formula or --elements".into(),
            ));
        }
    }
    .map_err(CliError::Usage)?;
    if let Some(limit) = command.grow_to {
        composition.grow_to(limit).map_err(CliError::Usage)?;
    }
    let mut options = Options {
        workers: command.workers.unwrap_or(1),
        population: command.population,
        max_relaxations_per_size: command.max_relaxations_per_size,
        steps: command.steps,
        seed: command.seed,
        random_only: command.random_only,
        explore: command.explore,
        live: command.live,
        budget: command.budget,
        grow_to: command.grow_to,
        restack: command.restack,
        space_groups: command.space_groups,
    };
    options.total(&composition).map_err(CliError::Usage)?;
    let primary = load_model(command.model, command.device)?;
    let workers = |model: &SearchModel| {
        command.workers.unwrap_or_else(|| match model {
            SearchModel::Pet(config) => config
                .search_workers(composition.max_atoms())
                .min(command.population)
                .min(command.max_relaxations_per_size),
            _ => 1,
        })
    };
    options.workers = workers(&primary);
    let dir = &command.output;
    let exe = std::env::current_exe().map_err(failed)?;
    let (report, json) = if let Some(name) = command.also_model {
        let secondary = load_model(
            name,
            match name {
                "mace-mp-0b3" => MlipDevice::Gpu,
                "pet-oam-l" => MlipDevice::Auto,
                _ => MlipDevice::Cpu,
            },
        )?;
        new_directory(dir)?;
        let (first, _) = search_one(
            &exe,
            &dir.join("primary"),
            composition.clone(),
            primary.clone(),
            options.clone(),
            err,
        )?;
        let secondary_workers = workers(&secondary);
        let (second, _) = search_one(
            &exe,
            &dir.join("secondary"),
            composition.clone(),
            secondary,
            Options {
                workers: secondary_workers,
                seed: options.seed.wrapping_add(1),
                ..options
            },
            err,
        )?;
        let _ = writeln!(
            err,
            "Relaxing {} secondary minima with {}.",
            second.candidates.len(),
            first.model
        );
        let (combined, refinements) = search::combine(
            &exe,
            &composition,
            &primary,
            first,
            second,
            &Cancel::default(),
        )
        .map_err(|e| CliError::Failed(e.to_string()))?;
        let mut file = fs::File::create_new(dir.join("refinements.jsonl")).map_err(failed)?;
        for row in refinements {
            let line = serde_json::to_string(&row).map_err(|e| CliError::Failed(e.to_string()))?;
            writeln!(file, "{line}").map_err(failed)?;
        }
        let json = write_report(dir, &combined, err)?;
        (combined, json)
    } else {
        search_one(&exe, dir, composition, primary, options, err)?
    };
    out.write_all(&json)
        .and_then(|()| writeln!(out))
        .map_err(CliError::Stdout)?;
    if report.candidates.is_empty() {
        return Err(CliError::Failed(
            "no converged crystals. See the search journals".into(),
        ));
    }
    Ok(())
}

fn load_model(name: &str, device: MlipDevice) -> Result<SearchModel, CliError> {
    Ok(match name {
        "pet-oam-l" => SearchModel::Pet(simulate::pet_config(device)?),
        "mace-mp-0b3" => {
            let dir = reshiki_mlip::mace_model_dir()
                .filter(|dir| dir.join("manifest.toml").is_file())
                .ok_or_else(|| {
                    CliError::Failed(
                        "Install MACE-MP-0b3 or set RESHIKI_MACE_MODEL to the converted model directory".into(),
                    )
                })?;
            SearchModel::MaceMetal(dir)
        }
        _ => SearchModel::Orb(simulate::mlip_open(name, device).map_err(CliError::Failed)?),
    })
}

fn failed(e: std::io::Error) -> CliError {
    CliError::Failed(e.to_string())
}

fn new_directory(dir: &Path) -> Result<(), CliError> {
    fs::create_dir(dir).map_err(|e| {
        CliError::Failed(format!(
            "cannot create new output directory {}: {e}",
            dir.display()
        ))
    })
}

fn search_one(
    exe: &Path,
    dir: &Path,
    composition: Composition,
    model: SearchModel,
    options: Options,
    err: &mut dyn Write,
) -> Result<(Report, Vec<u8>), CliError> {
    let total = options.total(&composition).map_err(CliError::Usage)?;
    new_directory(dir)?;
    let mut journal = fs::File::create_new(dir.join("attempts.jsonl")).map_err(failed)?;
    let mut live = if options.live {
        let mut file = fs::File::create_new(dir.join("live.js")).map_err(failed)?;
        let init = serde_json::json!({
            "model": model.identity().0, "elements": composition.symbols(),
            "variable": composition.is_variable(), "total": total, "seed": options.seed.to_string()
        });
        writeln!(file, "init({init});").map_err(failed)?;
        fs::write(
            dir.join("live.html"),
            include_str!("crystal_search/live.html"),
        )
        .map_err(failed)?;
        Some(file)
    } else {
        None
    };
    let mut rejected = None;
    let report = search::run(
        exe,
        composition,
        model,
        options,
        &Cancel::default(),
        |attempt, candidate, formula, floors| {
            let candidate = if attempt.status == "unconverged" {
                if let Some(c) = candidate {
                    let file = match &mut rejected {
                        Some(file) => file,
                        slot @ None => slot.insert(
                            fs::File::create_new(dir.join("unconverged.extxyz"))
                                .map_err(|e| Failure::Other(e.to_string()))?,
                        ),
                    };
                    let mut frame = Vec::new();
                    simulate::write_candidate(&mut frame, c)
                        .and_then(|()| file.write_all(&frame))
                        .map_err(|e| Failure::Other(e.to_string()))?;
                }
                None
            } else {
                candidate
            };
            if let Some(file) = &mut live {
                let event = serde_json::json!({
                    "id": attempt.id, "generation": attempt.generation, "operator": attempt.operator,
                    "status": attempt.status, "formula": formula, "energy_ev_per_atom": attempt.energy_ev_per_atom,
                    "candidate": candidate, "floors": floors,
                });
                writeln!(file, "record({event});")
                    .map_err(|e| Failure::Other(e.to_string()))?;
            }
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
    let json = write_report(dir, &report, err)?;
    if let Some(file) = live.as_mut() {
        if !report.warnings.is_empty() {
            let warnings = serde_json::json!(report.warnings);
            writeln!(file, "showWarnings({warnings});").map_err(failed)?;
        }
        writeln!(file, "finish();").map_err(failed)?;
    }
    Ok((report, json))
}

fn write_report(dir: &Path, report: &Report, err: &mut dyn Write) -> Result<Vec<u8>, CliError> {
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
    Ok(json)
}
