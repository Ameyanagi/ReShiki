//! Verify a saved or just-completed transition-state calculation.

use super::{Extras, IRC_RETURNS_TO_REACTANT};
use crate::{
    qcdata::{CalcResult, KCAL_PER_HARTREE, Settings, Status, Task, TransitionStateRun, XtbMethod},
    xtb_data::method_without_optimizer,
};

pub const IMAGINARY_CM1: f64 = 50.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssessmentIssue {
    FrequencyDisagreement,
    ReturnedToReactant,
    WrongEndpoints,
}

#[derive(Debug, PartialEq)]
pub struct Assessment {
    /// Electronic barrier above the optimized reactant in kcal/mol, when verified.
    pub refined_kcal: Option<f64>,
    pub highest_path_kcal: Option<f64>,
    /// Reason the barrier is unavailable, suitable for the endpoint-energy fallback.
    pub fallback_reason: Option<String>,
    pub issue: Option<AssessmentIssue>,
    pub imaginary: Option<usize>,
    pub imaginary_cm1: Option<f64>,
    pub worker_verified: bool,
    pub connects: bool,
}

/// Check the saddle and endpoints using the saved result and any live evidence.
pub fn assess_result(result: &CalcResult, live: Option<&Extras>) -> Assessment {
    let saved = saved_search(result);
    let frequencies = result.vibrations.as_ref().map(|v| &v.frequencies_cm1);
    let saved_count =
        frequencies.map(|frequencies| frequencies.iter().filter(|&&f| f < -IMAGINARY_CM1).count());
    let count = saved
        .map(|search| search.imaginary)
        .or_else(|| live.map(|extras| extras.num_imaginary))
        .or(saved_count);
    let reported = reported_reason(result);
    let disagreement = reported.and_then(disagreement_counts).or_else(|| {
        count
            .zip(saved_count)
            .filter(|(engine, worker)| engine != worker)
    });
    // Converged results passed both the endpoint and independent frequency checks.
    let accepted = matches!(result.status, Status::Converged);
    let saddle_converged = saved
        .map(|search| search.saddle_converged)
        .or_else(|| live.map(|extras| extras.saddle_converged))
        .unwrap_or(accepted);
    let gxtb = method_name(result) == XtbMethod::GXtb.label();
    let connects = if gxtb {
        use crate::qcdata::IrcEndpoint::{Product, Reactant};
        saved
            .and_then(|search| search.irc.as_ref())
            .is_some_and(|path| matches!(path.reached, [Reactant, Product] | [Product, Reactant]))
            && live.is_none_or(|extras| extras.connects)
    } else {
        live.map_or(accepted, |extras| extras.connects)
    };
    let worker_verified = !gxtb || saved_count == Some(1);
    let reliable = is_ts(result)
        && saddle_converged
        && count == Some(1)
        && worker_verified
        && disagreement.is_none()
        && connects
        && accepted;
    let energies = path_energies(result);
    let (deltas, candidate) = relative_energies(
        energies,
        result.energy_hartree,
        optimized_reactant_energy(result),
    );
    let refined_kcal = candidate.filter(|value| reliable && value.is_finite());
    let issue = match reported {
        _ if disagreement.is_some() => Some(AssessmentIssue::FrequencyDisagreement),
        Some(IRC_RETURNS_TO_REACTANT) => Some(AssessmentIssue::ReturnedToReactant),
        Some(reason) if wrong_endpoints(reason) => Some(AssessmentIssue::WrongEndpoints),
        _ => None,
    };
    let fallback_reason = if refined_kcal.is_some() {
        None
    } else if let Some((engine, worker)) = disagreement {
        Some(format!(
            "The two frequency checks disagree (engine {engine}, worker {worker})."
        ))
    } else if matches!(
        issue,
        Some(AssessmentIssue::ReturnedToReactant | AssessmentIssue::WrongEndpoints)
    ) {
        reported.map(readable_reason)
    } else if let Some(count) = count.filter(|&count| count >= 2) {
        Some(if count == 2 {
            "The search ended at a point with two imaginary frequencies.".into()
        } else {
            format!("The search ended at a point with {count} imaginary frequencies.")
        })
    } else if count == Some(0) {
        Some("The search ended at a point with no significant imaginary frequency.".into())
    } else if let Some(reason) = reported {
        Some(readable_reason(reason))
    } else if !saddle_converged {
        Some("The transition-state refinement did not converge.".into())
    } else if gxtb && !worker_verified {
        Some("The saved g-xTB result has no verified worker frequency spectrum.".into())
    } else if gxtb && !connects {
        Some("The saved g-xTB IRC does not verify both reactant and product endpoints.".into())
    } else {
        Some(
            "The saved result does not contain enough information to verify a transition state."
                .into(),
        )
    };
    let frequency = saved
        .and_then(|search| search.imaginary_cm1)
        .or_else(|| live.and_then(|extras| extras.engine_imaginary))
        .or_else(|| frequencies.and_then(|f| f.iter().copied().find(|&f| f < -IMAGINARY_CM1)));
    Assessment {
        refined_kcal,
        highest_path_kcal: deltas
            .into_iter()
            .filter(|value| value.is_finite())
            .reduce(f64::max),
        fallback_reason,
        issue,
        imaginary: count,
        imaginary_cm1: frequency,
        worker_verified,
        connects,
    }
}

pub fn reported_reason(result: &CalcResult) -> Option<&str> {
    match &result.status {
        Status::NotConverged { reason } | Status::Failed { reason } => Some(reason),
        Status::Converged => None,
    }
}

fn wrong_endpoints(reason: &str) -> bool {
    reason.starts_with("IRC reaches ") || reason.starts_with("IRC did not connect ")
}

fn disagreement_counts(reason: &str) -> Option<(usize, usize)> {
    let counts =
        reason.strip_prefix("engine/worker imaginary frequency counts disagree: engine ")?;
    let (engine, worker) = counts.split_once(", worker ")?;
    Some((engine.parse().ok()?, worker.parse().ok()?))
}

fn readable_reason(reason: &str) -> String {
    if reason == IRC_RETURNS_TO_REACTANT {
        "The path returned to the reactant on both sides. The bonds that should change may not match this drawing.".into()
    } else if reason == "saddle refinement did not converge" {
        "The transition-state refinement did not converge.".into()
    } else if reason.contains("on both sides") {
        reason.replacen("IRC reaches", "The reaction path reaches", 1) + "."
    } else if wrong_endpoints(reason) {
        reason.replacen("IRC", "The reaction path", 1) + "."
    } else if let Some(reason) = reason.strip_prefix("worker check failed: ") {
        format!("The independent frequency check failed: {reason}.")
    } else if let Some(reason) = reason.strip_prefix("IRC failed: ") {
        let short = if reason.starts_with("SCF failure") {
            "the electronic calculation did not converge"
        } else if reason.contains("step limit") {
            "the endpoint optimization reached its step limit"
        } else {
            reason
                .lines()
                .next()
                .unwrap_or(reason)
                .trim_end_matches('.')
        };
        format!("The reaction-path check could not finish: {short}.")
    } else {
        reason.to_owned()
    }
}

/// Use the saved calculation's electronic method throughout its presentation.
pub fn method_name(result: &CalcResult) -> &str {
    if let Settings::Xtb(settings) = &result.settings {
        if let Some(mlip) = &settings.mlip {
            return &mlip.model_name;
        }
        return settings.method.label();
    }
    if let Some(search) = saved_search(result) {
        return search.method.label();
    }
    result
        .provenance
        .method
        .as_deref()
        .map(method_without_optimizer)
        .filter(|method| !method.trim().is_empty())
        .unwrap_or("xTB")
}

pub fn is_ts(result: &CalcResult) -> bool {
    result.task == Task::TransitionState
}

pub fn saved_search(result: &CalcResult) -> Option<&TransitionStateRun> {
    result.run.as_ref()?.transition_state.as_deref()
}

pub fn path_energies(result: &CalcResult) -> &[f64] {
    result
        .trajectory
        .as_ref()
        .filter(|_| is_ts(result))
        .map_or(&[], |path| &path.energies_hartree)
}

pub fn optimized_reactant_energy(result: &CalcResult) -> Option<f64> {
    saved_search(result)
        .and_then(|search| search.endpoint_energies_hartree.map(|[r, _]| r))
        .or_else(|| path_energies(result).first().copied())
}

pub fn relative_energies(
    energies: &[f64],
    saddle: Option<f64>,
    reference: Option<f64>,
) -> (Vec<f64>, Option<f64>) {
    let Some(reactant) = reference.or_else(|| energies.first().copied()) else {
        return (vec![], None);
    };
    let delta = |energy| (energy - reactant) * KCAL_PER_HARTREE;
    (
        energies.iter().copied().map(delta).collect(),
        saddle.map(delta),
    )
}
