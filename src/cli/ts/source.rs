//! Admit a previous, verified GFN2 result without guessing legacy provenance.

use super::{bohr, geometry};
use crate::cli::{args::Ts, calc::Geometry, io};
use serde_json::Value;
use std::{fs, path::Path};

pub(super) struct Loaded {
    pub(super) report: Option<Value>,
    pub(super) geometries: [Geometry; 3],
}

fn geometries(dir: &Path) -> Result<[Geometry; 3], String> {
    let reactant = geometry::endpoint(&dir.join("reactant.xyz"))?;
    let product = geometry::endpoint(&dir.join("product.xyz"))?;
    let ts = geometry::endpoint(&dir.join("ts.xyz"))?;
    for structure in [&product, &ts] {
        geometry::check_sequence(&reactant.numbers, &structure.numbers)?;
    }
    Ok([reactant, product, ts])
}

pub(super) fn load(command: &mut Ts) -> Result<Option<Loaded>, String> {
    let Some(dir) = &command.from else {
        return Ok(None);
    };
    let fallback = "use --refine gxtb --ts TS.xyz with explicit endpoints or bond changes";
    let path = dir.join("report.json");
    if fs::symlink_metadata(&path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
        // Historical exports supply only geometry seeds, without verified energies.
        return Ok(Some(Loaded {
            report: None,
            geometries: geometries(dir)?,
        }));
    }
    let limit = reshiki_agent::ops::budget::Budgets::default().max_text_bytes;
    let text = io::read_input(Some(&path), limit).map_err(|error| {
        format!(
            "cannot verify the prior GFN2-xTB result in {}: {error}; {fallback}",
            path.display()
        )
    })?;
    let report: Value = serde_json::from_slice(&text)
        .map_err(|error| format!("invalid {}: {error}; {fallback}", path.display()))?;
    let text = |path: &str| report.pointer(path).and_then(Value::as_str);
    let flag = |path: &str| report.pointer(path).and_then(Value::as_bool);
    let null = |path: &str| report.pointer(path).is_some_and(Value::is_null);
    let number = |path: &str| {
        report
            .pointer(path)
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite())
    };
    let methods_agree = [
        "energies",
        "barriers",
        "endpoint_relaxation",
        "saddle",
        "frequencies",
        "worker_frequencies",
        "hessian",
        "irc",
        "path",
        "reactive_start",
        "work",
    ]
    .iter()
    .all(|key| text(&format!("/methods/{key}")) == Some("gfn2"))
        && ["energies", "barriers", "structures", "saddle", "irc"]
            .iter()
            .all(|key| text(&format!("/{key}/method")) == Some("gfn2"))
        && ["plus", "minus"]
            .iter()
            .all(|key| text(&format!("/irc/{key}/method")) == Some("gfn2"))
        && text("/structures/position_units") == Some("bohr");
    let verified = report.get("schema_version").and_then(Value::as_u64) == Some(2)
        && methods_agree
        && flag("/verified") == Some(true)
        && text("/settings/method") == Some("gfn2")
        && text("/energies/units") == Some("hartree")
        && text("/barriers/units") == Some("kcal/mol")
        && flag("/barriers/verified") == Some(true)
        && text("/settings/conventions") == Some("axtb")
        && null("/failure_reason")
        && null("/worker_check_error")
        && flag("/saddle/converged") == Some(true)
        && text("/saddle/reason") == Some("stationary")
        && report.get("imaginary_count").and_then(Value::as_u64) == Some(1)
        && report.get("worker_imaginary_count").and_then(Value::as_u64) == Some(1)
        && flag("/connects") == Some(true)
        && null("/irc_error");
    let connects = matches!(
        (text("/irc/plus/reached"), text("/irc/minus/reached")),
        (Some("Reactant"), Some("Product")) | (Some("Product"), Some("Reactant"))
    );
    let count = |key: &str| {
        report
            .get(key)
            .and_then(Value::as_array)
            .and_then(|frequencies| {
                frequencies.iter().try_fold(0, |count, value| {
                    value
                        .as_f64()
                        .filter(|value| value.is_finite())
                        .map(|value| {
                            count + usize::from(value < -reshiki_optimize::ts::IMAGINARY_CM1)
                        })
                })
            })
            == Some(1)
    };
    // A GFN2 source ran in the gas phase or in one of the app's ALPB solvents.
    let solvent = match report.pointer("/settings/solvent") {
        Some(Value::Null) => Some(None),
        Some(value) => crate::science::SOLVENTS
            .into_iter()
            .find(|&name| {
                serde_json::to_value(reshiki_xtb_jobs::method::alpb(
                    crate::qcdata::XtbMethod::Gfn2Xtb,
                    name,
                ))
                .is_ok_and(|expected| expected == *value)
            })
            .map(Some),
        None => None,
    };
    let Some(solvent) = solvent.filter(|_| {
        verified && connects && count("frequencies_cm1") && count("worker_frequencies_cm1")
    }) else {
        return Err(format!(
            "{} does not prove a verified GFN2-xTB transition state; {fallback}",
            path.display()
        ));
    };
    let numbers: Vec<u8> = report
        .pointer("/structures/numbers")
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .ok_or_else(|| format!("{} lacks atom provenance; {fallback}", path.display()))?;
    // Keep the admitted coordinates: reopening these paths later could follow
    // a changed directory symlink and combine two different source runs.
    let geometries = geometries(dir)?;
    for (name, geometry) in ["reactant", "product", "ts"].into_iter().zip(&geometries) {
        let positions: Vec<f64> = report
            .pointer(&format!("/structures/{name}"))
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok())
            .ok_or_else(|| {
                format!(
                    "{} lacks {name} geometry provenance; {fallback}",
                    path.display()
                )
            })?;
        let xyz = bohr(geometry);
        if geometry.numbers != numbers
            || positions.len() != xyz.len()
            || positions
                .iter()
                .zip(xyz)
                .any(|(&a, b)| !a.is_finite() || (a - b).abs() > 1e-8)
        {
            return Err(format!(
                "{name}.xyz no longer matches the verified source report; {fallback}"
            ));
        }
        if number(&format!("/energies/{name}")).is_none() {
            return Err(format!(
                "the verified source report has no finite {name} energy"
            ));
        }
    }
    let ts = number("/energies/ts").ok_or("missing TS energy")?;
    for (barrier, endpoint) in [("forward", "reactant"), ("reverse", "product")] {
        let energy = number(&format!("/energies/{endpoint}")).ok_or("missing endpoint energy")?;
        let expected = (ts - energy) * reshiki_optimize::KCAL_PER_HARTREE;
        if !number(&format!("/barriers/{barrier}"))
            .is_some_and(|value| (value - expected).abs() < 1e-8)
        {
            return Err(format!(
                "the source {barrier} barrier does not match its GFN2-xTB endpoint and saddle energies; {fallback}"
            ));
        }
    }
    let charge = report
        .pointer("/settings/charge")
        .and_then(Value::as_i64)
        .and_then(|value| i32::try_from(value).ok())
        .ok_or("the source report has no valid molecular charge")?;
    let uhf = report
        .pointer("/settings/uhf")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or("the source report has no valid unpaired electron count")?;
    if (command.charge_explicit && command.charge != charge)
        || command.uhf.is_some_and(|value| value != uhf)
    {
        return Err("--charge or --uhf disagrees with the verified source report".into());
    }
    if command.solvent.is_some_and(|name| Some(name) != solvent) {
        return Err(format!(
            "--alpb disagrees with the verified source report, which ran in {}",
            solvent.unwrap_or("the gas phase")
        ));
    }
    command.charge = charge;
    command.uhf = Some(uhf);
    command.solvent = solvent;
    Ok(Some(Loaded {
        report: Some(report),
        geometries,
    }))
}
