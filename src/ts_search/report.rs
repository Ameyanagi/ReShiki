//! Convert worker reports into the calculations and path data used by callers.

use super::{
    Discovered, DiscoveredMinimum, DiscoveredPath, DiscoveredSegment, Extras, Report, RunInfo,
};
use crate::qcdata::{
    CalcResult, Frame, TransitionStateContext, TransitionStateId, TransitionStateMapping,
    TransitionStateRun, XtbMethod,
};
use reshiki_optimize::ANGSTROM_PER_BOHR;
use std::sync::Arc;

/// Drawing and calculation metadata captured when an arrow search begins.
#[derive(Clone, Copy, Debug)]
pub struct ReportMetadata<'a> {
    pub method: XtbMethod,
    pub arrow: u64,
    pub refined_from: Option<TransitionStateId>,
    pub free_energy: bool,
    pub mapping: &'a TransitionStateMapping,
    pub context: &'a TransitionStateContext,
}

/// The converted arrow result and the accompanying worker data.
pub struct FinishedReport {
    pub result: CalcResult,
    pub frames: Vec<Frame>,
    pub extras: Extras,
    pub info: RunInfo,
    pub discovered: Option<DiscoveredPath>,
}

/// Finish a single-arrow search, ready for its result and frames to be attached.
pub fn finish_report(
    mut report: Report,
    metadata: ReportMetadata<'_>,
    keep_full: bool,
) -> FinishedReport {
    report.result.keep_full = keep_full;
    finish(report, metadata, Scope::Arrow)
}

/// Finish a reaction scheme step using its separated-species energy convention.
pub fn finish_scheme_report(report: Report, metadata: ReportMetadata<'_>) -> FinishedReport {
    finish(report, metadata, Scope::Scheme)
}

#[derive(Clone, Copy)]
enum Scope {
    Arrow,
    Scheme,
    Local,
}

fn finish(mut report: Report, metadata: ReportMetadata<'_>, scope: Scope) -> FinishedReport {
    complete_result(&mut report.result, &mut report.extras, metadata, scope);
    let discovered = report
        .discovered
        .zip(report.frames.first())
        .map(|(path, template)| discovered_path(path, template, metadata));
    FinishedReport {
        result: report.result,
        frames: report.frames,
        extras: report.extras,
        info: report.info,
        discovered,
    }
}

fn complete_result(
    result: &mut CalcResult,
    extras: &mut Extras,
    metadata: ReportMetadata<'_>,
    scope: Scope,
) {
    let Some(run) = &mut result.run else {
        return;
    };
    let local = matches!(scope, Scope::Local);
    let mut diagnostics = extras.diagnostics.clone();
    match scope {
        Scope::Arrow if !extras.worker_frequencies.is_empty() => {
            diagnostics.push((
                "Worker frequencies (cm⁻¹)".into(),
                extras
                    .worker_frequencies
                    .iter()
                    .map(|value| format!("{value:.1}"))
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
        }
        Scope::Scheme | Scope::Local if metadata.free_energy => {
            let convention = if local {
                "Thermal corrections use the independently checked saddle and the exact certified minimum geometries."
            } else {
                "Barrier uses separately optimized reactant species; endpoint-complex frequencies were not calculated."
            };
            diagnostics.push(("Free-energy convention".into(), convention.into()));
        }
        _ => {}
    }
    run.transition_state = Some(Box::new(TransitionStateRun {
        independent_endpoints: None,
        separated_reactants_hartree: None,
        method: metadata.method,
        refined_from: match scope {
            Scope::Arrow => metadata.refined_from,
            Scope::Scheme | Scope::Local => None,
        },
        arrow: (!local).then_some(metadata.arrow),
        free_energy: metadata.free_energy,
        endpoint_energies_hartree: Some(extras.endpoint_energies_hartree),
        endpoint_thermo: extras.endpoint_thermo.clone(),
        reached_positions_angstrom: extras.reached_positions_angstrom.clone(),
        saddle_converged: extras.saddle_converged,
        imaginary: extras.num_imaginary,
        imaginary_cm1: extras.engine_imaginary,
        climbing_image: extras.climbing,
        irc: extras.irc.take(),
        forming_bonds: std::mem::take(&mut extras.forming),
        breaking_bonds: std::mem::take(&mut extras.breaking),
        mapping: if local {
            TransitionStateMapping {
                formed: Vec::new(),
                broken: Vec::new(),
                hydrogen_moves: Vec::new(),
                automatic: true,
            }
        } else {
            metadata.mapping.clone()
        },
        diagnostics,
        context: (!local).then(|| metadata.context.clone()),
    }));
}

fn discovered_path(
    mut path: Discovered,
    template: &Frame,
    metadata: ReportMetadata<'_>,
) -> DiscoveredPath {
    DiscoveredPath {
        minima: path
            .minima
            .into_iter()
            .zip(path.minimum_gibbs_corrections_hartree)
            .enumerate()
            .map(
                |(id, (minimum, gibbs_correction_hartree))| DiscoveredMinimum {
                    drawn: path.drawn.remove(&id),
                    frame: Arc::new(Frame {
                        positions_angstrom: minimum
                            .positions
                            .as_chunks::<3>()
                            .0
                            .iter()
                            .map(|xyz| xyz.map(|x| x * ANGSTROM_PER_BOHR))
                            .collect(),
                        ..template.clone()
                    }),
                    energy_hartree: minimum.energy,
                    gibbs_correction_hartree,
                },
            )
            .collect(),
        order: path.order,
        segments: path
            .edges
            .into_iter()
            .map(|edge| {
                // A local saddle claims its own endpoints and IRC.
                let mut report = Arc::unwrap_or_clone(edge.report);
                complete_result(
                    &mut report.result,
                    &mut report.extras,
                    metadata,
                    Scope::Local,
                );
                DiscoveredSegment {
                    reactant: edge.reactant,
                    product: edge.product,
                    ts: Arc::new(report.result),
                    frames: report.frames.into_iter().map(Arc::new).collect(),
                }
            })
            .collect(),
        gaps: path.gaps,
        diagnostics: path.diagnostics,
    }
}
