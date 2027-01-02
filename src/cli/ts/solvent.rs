//! XYZ searches use the drawing level's solvent names with either xTB model.
use crate::qcdata::SolventModel;
#[cfg(any(feature = "xtb", feature = "mlip"))]
use crate::qcdata::{Solvent, XtbMethod};
use std::ffi::OsStr;

fn canonical(name: &str) -> Option<&'static str> {
    crate::science::SOLVENTS
        .into_iter()
        .find(|solvent| solvent.eq_ignore_ascii_case(name))
}

pub(super) fn key(model: SolventModel) -> &'static str {
    match model {
        SolventModel::Alpb => "alpb",
        SolventModel::Gbsa => "gbsa",
    }
}

pub(super) fn parse(
    alpb: Option<&OsStr>,
    gbsa: Option<&OsStr>,
) -> Result<Option<(SolventModel, &'static str)>, String> {
    let (model, name) = match (alpb, gbsa) {
        (Some(_), Some(_)) => return Err("--alpb and --gbsa cannot be combined".into()),
        (None, None) => return Ok(None),
        (Some(name), None) => (SolventModel::Alpb, name),
        (None, Some(name)) => (SolventModel::Gbsa, name),
    };
    let name = name.to_str().and_then(canonical).ok_or_else(|| {
        format!(
            "--{} must be one of {}",
            key(model),
            crate::science::SOLVENTS.join(", ")
        )
    })?;
    Ok(Some((model, name)))
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
pub(super) fn worker(method: XtbMethod, model: SolventModel, name: &str) -> Solvent {
    use reshiki_xtb_jobs::method;
    Solvent {
        correction: method::solvent_correction(method),
        ..method::solvent(model, name)
    }
}

/// Match the exact settings a GFN2 source writes, including its state and
/// absence of a composite correction. Refinement sets its own correction.
#[cfg(any(feature = "xtb", feature = "mlip"))]
pub(super) fn source(value: &serde_json::Value) -> Option<(SolventModel, &'static str)> {
    let model = serde_json::from_value(value.get("model")?.clone()).ok()?;
    let name = canonical(value.get("name")?.as_str()?)?;
    let expected = worker(XtbMethod::Gfn2Xtb, model, name);
    (serde_json::to_value(expected).ok()? == *value).then_some((model, name))
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
pub(super) fn label((model, name): (SolventModel, &str)) -> String {
    match model {
        SolventModel::Alpb => name.to_owned(),
        SolventModel::Gbsa => format!("GBSA {name}"),
    }
}
