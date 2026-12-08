use super::assert_undoable_native_edit;
use crate::document::Document;
use crate::graphics::{EnergyProfileKind, EnergyUnit};
use crate::qcdata::{CalcResult, Frame};
use crate::reaction_profile::{path, plan::Plan, source_reactions};
use crate::xtb_data::{
    Level,
    arrow::placement_arrow,
    ts::{DiscoveredMinimum, DiscoveredPath, DiscoveredSegment, DrawnSpecies, saved_search},
};
use serde::Deserialize;
use std::sync::Arc;

const CAPTURE: &str = include_str!("desktop-path-capture.txt");
const INPUTS: &str = include_str!("desktop-path-inputs.jsonl");

#[derive(Deserialize)]
struct Replay {
    case: String,
    before: Option<Document>,
    unit: EnergyUnit,
    report: CapturedReport,
    default_kind: EnergyProfileKind,
    overall: [Option<f64>; 2],
}

#[derive(Deserialize)]
struct CapturedReport {
    arrows: Vec<u64>,
    species: Vec<CapturedSpecies>,
    steps: Vec<CapturedStep>,
    preferred_gibbs: bool,
}

#[derive(Deserialize)]
struct CapturedSpecies {
    species: usize,
    frame: Arc<Frame>,
    result: Arc<CalcResult>,
}

#[derive(Deserialize)]
struct CapturedStep {
    arrow: u64,
    level: crate::science::Level,
    transition_state_requested: bool,
    ts: Option<Arc<CalcResult>>,
    discovered: Option<CapturedPath>,
    frames: Vec<Arc<Frame>>,
    energy: Option<f64>,
    gibbs: Option<f64>,
    barrier: Option<f64>,
    free_barrier: Option<f64>,
}

impl CapturedStep {
    fn into_step(self) -> path::StepValue {
        let mut step = path::StepValue::empty(self.arrow, Level::from_doc(&self.level));
        step.transition_state_requested = self.transition_state_requested;
        step.ts = self.ts;
        step.discovered = self.discovered.map(CapturedPath::into_path);
        step.frames = self.frames;
        step.energy = self.energy;
        step.gibbs = self.gibbs;
        step.barrier = self.barrier;
        step.free_barrier = self.free_barrier;
        step
    }
}

#[derive(Deserialize)]
struct CapturedPath {
    order: Vec<usize>,
    minima: Vec<CapturedMinimum>,
    segments: Vec<CapturedSegment>,
}

#[derive(Deserialize)]
struct CapturedMinimum {
    drawn: Option<CapturedDrawn>,
    frame: Arc<Frame>,
    energy_hartree: f64,
    gibbs_correction_hartree: Option<f64>,
}

#[derive(Deserialize)]
struct CapturedDrawn {
    atoms: Vec<u64>,
    label: String,
    baseline: String,
}

#[derive(Deserialize)]
struct CapturedSegment {
    reactant: usize,
    product: usize,
    ts: Arc<CalcResult>,
    frames: Vec<Arc<Frame>>,
}

impl CapturedPath {
    fn into_path(self) -> DiscoveredPath {
        DiscoveredPath {
            order: self.order,
            minima: self
                .minima
                .into_iter()
                .map(|minimum| DiscoveredMinimum {
                    drawn: minimum.drawn.map(|drawn| DrawnSpecies {
                        atoms: drawn.atoms,
                        label: drawn.label,
                        baseline: drawn.baseline,
                    }),
                    frame: minimum.frame,
                    energy_hartree: minimum.energy_hartree,
                    gibbs_correction_hartree: minimum.gibbs_correction_hartree,
                })
                .collect(),
            segments: self
                .segments
                .into_iter()
                .map(|segment| DiscoveredSegment {
                    reactant: segment.reactant,
                    product: segment.product,
                    ts: segment.ts,
                    frames: segment.frames,
                })
                .collect(),
            gaps: vec![],
            diagnostics: vec![],
        }
    }
}

fn input(case: &str) -> Replay {
    INPUTS
        .lines()
        .map(|line| serde_json::from_str::<Replay>(line).unwrap())
        .find(|replay| replay.case == case)
        .unwrap()
}

fn replay_refresh(case: &str, reset: bool) {
    let Replay {
        before,
        unit,
        report,
        default_kind,
        overall,
        ..
    } = input(case);
    let before = before.unwrap_or_else(|| input("discovered-canceled").before.unwrap());
    let expected = CAPTURE
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find_map(|(name, native)| (case == name).then_some(native))
        .unwrap();
    let mut doc = before.clone();
    let captured: Document = serde_json::from_str(expected).unwrap();
    // The previous slice covers storing science. Start from that completed
    // store with the original figures, which are the input to this refresh.
    doc.science = captured.science;
    let level = Level::from_doc(&report.steps[0].level);
    let mut path_report = path::Report {
        species: report
            .species
            .into_iter()
            .map(|value| path::SpeciesValue {
                species: value.species,
                level,
                frame: value.frame,
                result: value.result,
                launch: None,
            })
            .collect(),
        steps: report
            .steps
            .into_iter()
            .map(|step| Some(step.into_step()))
            .collect(),
    };
    let (plan, row_arrow) = match report.arrows.as_slice() {
        &[arrow] => {
            let result = doc
                .science
                .results
                .iter()
                .rev()
                .find_map(|stored| {
                    (saved_search(&stored.result)?.arrow == Some(arrow)).then_some(&stored.result)
                })
                .unwrap();
            let expected_step = path_report.steps[0].as_ref().unwrap();
            let (plan, step, _) = path::from_search(
                &doc,
                arrow,
                result,
                expected_step.discovered.as_ref().unwrap(),
                |_| None,
            )
            .unwrap();
            assert_eq!(step.arrow, expected_step.arrow);
            assert_eq!(step.level, expected_step.level);
            assert_eq!(step.energy, expected_step.energy);
            assert_eq!(step.gibbs, expected_step.gibbs);
            path_report.steps[0] = Some(step);
            let stale = before.graphics[1].energy_profile.as_ref().unwrap();
            assert!(source_reactions(&before, stale).is_none());
            (plan, placement_arrow(&doc, result))
        }
        arrows => (Plan::read(&doc, arrows).unwrap(), None),
    };
    assert_eq!(
        path::default_gibbs(&plan, &path_report, report.preferred_gibbs),
        Some(default_kind == EnergyProfileKind::Gibbs),
    );
    assert_eq!(
        [false, true].map(|gibbs| path::overall(&plan, &path_report, gibbs)),
        overall
    );
    assert_eq!(
        path::refresh_linked(&mut doc, &before, &plan, &path_report, unit, |_| {}),
        reset
    );
    assert_undoable_native_edit(doc, before, row_arrow, expected);
}

#[test]
fn canceled_discovered_path_keeps_the_gap_and_the_authored_zero() {
    replay_refresh("discovered-canceled", false);
}

#[test]
fn discovered_rerun_closes_the_gap_and_skips_the_stale_copy() {
    replay_refresh("discovered-rerun", true);
}

#[test]
fn scheme_retry_refreshes_both_energy_quantities_with_a_resting_state() {
    replay_refresh("scheme-step-retry", true);
}
