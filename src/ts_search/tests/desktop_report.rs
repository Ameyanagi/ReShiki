use super::super::*;
use crate::qcdata::{
    IrcPath, Thermo, TransitionStateContext, TransitionStateId, TransitionStateMapping, XtbMethod,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct CapturedInput {
    method: XtbMethod,
    arrow: u64,
    refined_from: Option<TransitionStateId>,
    free_energy: bool,
    mapping: TransitionStateMapping,
    context: TransitionStateContext,
    keep_full: bool,
    report: CapturedReport,
}

#[derive(Deserialize)]
struct CapturedReport {
    result: CalcResult,
    frames: Vec<Frame>,
    extras: CapturedExtras,
    discovered: Option<CapturedPath>,
}

#[derive(Deserialize)]
struct CapturedExtras {
    endpoint_energies_hartree: [f64; 2],
    endpoint_thermo: Option<[Option<Thermo>; 2]>,
    neb_converged: bool,
    image_positions: Vec<Vec<[f64; 3]>>,
    reached_positions_angstrom: Vec<[f64; 3]>,
    saddle_converged: bool,
    num_imaginary: usize,
    diagnostics: Vec<(String, String)>,
    connects: bool,
    climbing: usize,
    engine_imaginary: Option<f64>,
    worker_frequencies: Vec<f64>,
    irc: Option<IrcPath>,
    forming: Vec<[usize; 2]>,
    breaking: Vec<[usize; 2]>,
}

#[derive(Deserialize)]
struct CapturedPath {
    minima: Vec<(Vec<f64>, f64)>,
    minimum_gibbs_corrections_hartree: Vec<Option<f64>>,
    order: Vec<usize>,
    edges: Vec<(usize, usize, CapturedReport)>,
    gaps: Vec<(usize, usize, String)>,
    diagnostics: Vec<String>,
}

impl From<CapturedReport> for Report {
    fn from(captured: CapturedReport) -> Self {
        let extras = captured.extras;
        Self {
            result: captured.result,
            frames: captured.frames,
            // The original fixtures had no refinement candidate or worker log.
            info: RunInfo::default(),
            extras: Extras {
                endpoint_energies_hartree: extras.endpoint_energies_hartree,
                endpoint_thermo: extras.endpoint_thermo,
                neb_converged: extras.neb_converged,
                candidate: None,
                image_positions: extras.image_positions,
                reached_positions_angstrom: extras.reached_positions_angstrom,
                saddle_converged: extras.saddle_converged,
                num_imaginary: extras.num_imaginary,
                diagnostics: extras.diagnostics,
                connects: extras.connects,
                climbing: extras.climbing,
                engine_imaginary: extras.engine_imaginary,
                worker_frequencies: extras.worker_frequencies,
                irc: extras.irc,
                forming: extras.forming,
                breaking: extras.breaking,
            },
            discovered: captured.discovered.map(|path| Discovered {
                drawn: BTreeMap::new(),
                minima: path
                    .minima
                    .into_iter()
                    .map(|(positions, energy)| ts::Minimum { positions, energy })
                    .collect(),
                minimum_gibbs_corrections_hartree: path.minimum_gibbs_corrections_hartree,
                order: path.order,
                edges: path
                    .edges
                    .into_iter()
                    .map(|(reactant, product, report)| DiscoveredEdge {
                        reactant,
                        product,
                        report: Arc::new(report.into()),
                    })
                    .collect(),
                gaps: path
                    .gaps
                    .into_iter()
                    .map(|(reactant, product, reason)| DiscoveredGap {
                        reactant,
                        product,
                        reason,
                    })
                    .collect(),
                diagnostics: path.diagnostics,
            }),
        }
    }
}

fn result_json(result: &CalcResult) -> Value {
    // Match the capture’s zeroed elapsed seconds and omitted finish stamps.
    let mut result = result.clone();
    if let Some(run) = &mut result.run {
        run.seconds = 0.;
        run.finished = None;
    }
    json!(result)
}

fn capture_line(kind: &str, name: &str) -> &'static str {
    let prefix = format!("{kind} {name} ");
    include_str!("desktop-report-capture.txt")
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap()
}

fn captured_input(name: &str) -> CapturedInput {
    serde_json::from_str(capture_line("INPUT", name)).unwrap()
}

fn replay_capture(name: &str) -> (FinishedReport, &'static str) {
    let input = captured_input(name);
    let metadata = ReportMetadata {
        method: input.method,
        arrow: input.arrow,
        refined_from: input.refined_from,
        free_energy: input.free_energy,
        mapping: &input.mapping,
        context: &input.context,
    };
    let finished = finish_report(input.report.into(), metadata, input.keep_full);
    (finished, capture_line("OUTPUT", name))
}

fn replay(name: &str) {
    let (finished, output) = replay_capture(name);
    // Compare directly with the JSON slices written by the original desktop.
    let (discovered, rest) = output
        .strip_prefix("{\"discovered\":")
        .unwrap()
        .split_once(",\"fallback_reason\":")
        .unwrap();
    let (_, result) = rest.split_once(",\"result\":").unwrap();
    let result = result.strip_suffix('}').unwrap();
    let path = finished.discovered.as_ref().map(|path| json!({
        "minima": path.minima.iter().map(|m| (&m.frame, m.energy_hartree, m.gibbs_correction_hartree)).collect::<Vec<_>>(),
        "order": path.order,
        "segments": path.segments.iter().map(|s| (s.reactant, s.product, result_json(&s.ts), &s.frames)).collect::<Vec<_>>(),
        "gaps": path.gaps.iter().map(|g| (g.reactant, g.product, &g.reason)).collect::<Vec<_>>(),
        "diagnostics": path.diagnostics,
    }));
    assert_eq!(
        result_json(&finished.result).to_string(),
        result,
        "{name} result"
    );
    assert_eq!(
        json!(path).to_string(),
        discovered,
        "{name} discovered path"
    );
}

#[test]
fn claisen_report_matches_desktop_capture() {
    replay("claisen");
}

#[test]
fn connected_irc_report_matches_desktop_capture() {
    replay("connected-irc");
}

#[test]
fn frequency_disagreement_matches_desktop_capture() {
    replay("frequency-disagreement");
}

#[test]
fn discovered_saddle_matches_desktop_capture() {
    replay("discovered-path");
}

#[test]
fn scheme_steps_use_the_separated_species_convention() {
    // The original scheme step conversion, transition_result(.., false) in
    // app/xtb/ts/scheme/run/worker.rs at e985275a8: no refinement lineage, no
    // worker-frequency row, and the separated-species row when free energy is on.
    let input = captured_input("frequency-disagreement");
    let refined_from = captured_input("connected-irc").refined_from;
    assert!(refined_from.is_some());
    let report: Report = input.report.into();
    assert!(!report.extras.worker_frequencies.is_empty());
    let mut rows = report.extras.diagnostics.clone();
    rows.push((
        "Free-energy convention".into(),
        "Barrier uses separately optimized reactant species; endpoint-complex frequencies were not calculated.".into(),
    ));
    let finished = finish_scheme_report(
        report,
        ReportMetadata {
            method: input.method,
            arrow: input.arrow,
            refined_from,
            free_energy: true,
            mapping: &input.mapping,
            context: &input.context,
        },
    );
    let run = finished.result.run.unwrap().transition_state.unwrap();
    assert_eq!(run.refined_from, None);
    assert_eq!(run.arrow, Some(input.arrow));
    assert_eq!(run.mapping, input.mapping);
    assert_eq!(run.context, Some(input.context));
    assert_eq!(run.diagnostics, rows);
}

fn replay_assessment(name: &str) {
    let (finished, output) = replay_capture(name);
    let (_, details) = output.split_once(",\"fallback_reason\":").unwrap();
    let (fallback_reason, details) = details.split_once(",\"refined_kcal\":").unwrap();
    let (refined_kcal, _) = details.split_once(",\"result\":").unwrap();
    let assessment = assess_result(&finished.result, Some(&finished.extras));
    assert_eq!(
        json!(assessment.fallback_reason).to_string(),
        fallback_reason,
        "{name} fallback reason"
    );
    assert_eq!(
        json!(assessment.refined_kcal).to_string(),
        refined_kcal,
        "{name} refined barrier"
    );
}

#[test]
fn claisen_barrier_matches_desktop_capture() {
    replay_assessment("claisen");
}

#[test]
fn connected_irc_barrier_matches_desktop_capture() {
    replay_assessment("connected-irc");
}

#[test]
fn frequency_disagreement_reason_matches_desktop_capture() {
    replay_assessment("frequency-disagreement");
}

#[test]
fn discovered_path_reason_matches_desktop_capture() {
    replay_assessment("discovered-path");
}
