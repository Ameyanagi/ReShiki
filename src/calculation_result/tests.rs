use super::*;
use crate::document::History;
use crate::models3d::Model3d;
use serde::Deserialize;
use std::sync::Arc;

const CAPTURE: &str = include_str!("tests/desktop-store-capture.txt");
const INPUTS: &str = include_str!("tests/desktop-store-inputs.jsonl");

#[derive(Deserialize)]
struct Replay {
    before: Document,
    frame: Arc<Frame>,
    atoms: Vec<Option<u64>>,
    baseline: String,
    generated: Model3d,
    replacement: Option<usize>,
    result: CalcResult,
    frames: Vec<Frame>,
    segments: Vec<(Arc<CalcResult>, Vec<Arc<Frame>>)>,
    reaction: Option<u64>,
    fill_results: Option<usize>,
}

impl Replay {
    fn read(case: usize) -> Self {
        let mut replay: Self = serde_json::from_str(INPUTS.lines().nth(case).unwrap()).unwrap();
        if let Some(count) = replay.fill_results {
            let results = &mut replay.before.science.results;
            results.resize(count, results[0].clone());
        }
        replay
    }

    fn prepare(&self) -> Result<PreparedStore<'_>, ScienceError> {
        let generated =
            CalculationModel::new(&self.before, self.generated.clone(), self.replacement);
        let segments: Vec<_> = self
            .segments
            .iter()
            .map(|(ts, frames)| DiscoveredSegment {
                reactant: 0,
                product: 2,
                ts: ts.clone(),
                frames: frames.clone(),
            })
            .collect();
        let launch = Launch {
            frame: self.frame.clone(),
            atoms: self.atoms.clone(),
            baseline: self.baseline.clone(),
        };
        prepare_store(
            &self.before,
            StoreInput {
                launch: &launch,
                frames: &self.frames,
                result: &self.result,
                generated: Some(&generated),
                accepted: None,
                pushed: false,
                same_source: true,
                segments: &segments,
                energy_arrow: None,
            },
        )
    }
}

fn assert_native_json(doc: &Document, expected: &str) {
    let mut normalized = doc.clone();
    for stored in &mut normalized.science.results {
        if let Some(run) = &mut Arc::make_mut(&mut stored.result).run {
            run.seconds = 0.;
            run.finished = None;
        }
    }
    // A caption's height comes from the platform's text measurement, so the caption and
    // the 3D model placed below it sit about 0.4 units lower on Linux than in this macOS
    // capture. Those positions may differ by up to one unit; every other byte must match.
    let captured: Document = serde_json::from_str(expected).unwrap();
    let near = |a: crate::document::Point, b: crate::document::Point| {
        (a.x - b.x).abs() <= 1. && (a.y - b.y).abs() <= 1.
    };
    for (annotation, captured) in normalized.annotations.iter_mut().zip(&captured.annotations) {
        assert!(
            near(annotation.position, captured.position),
            "caption {} moved",
            annotation.id
        );
        annotation.position = captured.position;
    }
    for (model, captured) in normalized.models.iter_mut().zip(&captured.models) {
        assert!(near(model.offset, captured.offset), "3D model offset moved");
        model.offset = captured.offset;
    }
    let actual = serde_json::to_string(&normalized).unwrap();
    assert!(
        actual == expected,
        "native JSON first differs at byte {} (actual length {}, capture length {})",
        actual
            .bytes()
            .zip(expected.bytes())
            .position(|(a, b)| a != b)
            .unwrap_or(actual.len().min(expected.len())),
        actual.len(),
        expected.len(),
    );
}

fn replay_success(case: usize, name: &str) {
    let replay = Replay::read(case);
    let staged = replay.prepare().unwrap();
    assert!(staged.details().segment_errors.is_empty());
    let CommittedStore {
        mut document,
        edit,
        details,
    } = commit_store(staged).unwrap();
    assert_eq!(details.reaction_arrow, replay.reaction);
    assert!(!details.geometry_applied, "store the start model for a TS");
    let result = &details.stored(&document).unwrap().result;
    assert_eq!(details.result_key, science::result_key(result));
    assert_eq!(details.transition_state_id, result.transition_state_id());
    assert!(
        edit.commit(&mut document, &mut History::default(), false)
            .recorded
    );
    let expected = CAPTURE
        .lines()
        .find_map(|line| {
            let (case, json) = line.split_once('\t')?;
            (case == name).then_some(json)
        })
        .unwrap();
    assert_native_json(&document, expected);
}

#[test]
fn barrier_places_the_start_model_under_its_species() {
    replay_success(0, "barrier");
}

#[test]
fn stale_model_replacement_keeps_appearance_and_the_figure_link() {
    replay_success(1, "replacement");
}

#[test]
fn duplicate_local_saddle_is_stored_once_before_the_arrow_result() {
    replay_success(2, "duplicate");
}

#[test]
fn main_result_over_the_science_budget_discards_the_staged_local_saddle() {
    let replay = Replay::read(3);
    // The capture header records that the original app left this document unchanged.
    assert!(matches!(replay.prepare(), Err(ScienceError::TooLarge)));
}
