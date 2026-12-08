use super::*;
use crate::calculation_result::OrbitalRefresh;
use crate::document::{History, Point};
use crate::graphics::Graphic;
use crate::orbital_levels::Column;
use crate::qcdata::Frame;
use crate::reaction_energy::{Totals, reaction_energy_kcal};
use crate::transaction;
use crate::xtb_data::{Level, arrow::reaction_label, ts::assess_result};
use serde::Deserialize;

const CAPTURE: &str = include_str!("tests/desktop-profile-capture.txt");
const INPUTS: &str = include_str!("tests/desktop-profile-inputs.jsonl");

#[derive(Deserialize)]
struct Replay {
    before: Document,
    staged: Option<Document>,
    row_arrow: Option<u64>,
    recipe: Option<Recipe>,
    fresh: Option<EnergyProfile>,
    mo: Option<MoRecipe>,
}

#[derive(Deserialize)]
struct Recipe {
    arrow: u64,
    unit: EnergyUnit,
    energy: f64,
    #[serde(flatten)]
    source: Source,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Source {
    Search {
        result: usize,
        barrier: Option<f64>,
    },
    Endpoints {
        level: crate::science::Level,
        gibbs: Option<f64>,
        frames: [Vec<Arc<Frame>>; 2],
    },
}

#[derive(Deserialize)]
struct MoRecipe {
    atoms: Vec<Option<u64>>,
    result_key: String,
    columns: Vec<Column>,
    alpha_gap: bool,
}

impl Replay {
    fn read(case: &str) -> Self {
        let input_case = if case == "stale-source" {
            "rerun"
        } else {
            case
        };
        let prefix = format!(r#"{{"case":"{input_case}","#);
        let input = INPUTS
            .lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap();
        let mut replay: Self = serde_json::from_str(input).unwrap();
        if case == "stale-source" {
            for doc in [&mut replay.before, replay.staged.as_mut().unwrap()] {
                let profile = doc.graphics[0].energy_profile.as_mut().unwrap();
                profile.source_key = "b".repeat(64);
            }
        }
        replay
    }

    fn build_profile(&self) -> EnergyProfile {
        let Recipe {
            arrow,
            unit,
            energy,
            source,
        } = self.recipe.as_ref().unwrap();
        let doc = self.staged.as_ref().unwrap_or(&self.before);
        let reaction = reactions::preview(doc, *arrow).unwrap();
        let names = reaction_label(doc, Some(&reaction), |_| None).endpoint_names();
        let actual = match source {
            Source::Search { result, barrier } => {
                let result = &doc.science.results[*result].result;
                let assessed = assess_result(result, None).refined_kcal;
                assert_eq!(assessed, *barrier);
                assert_eq!(reaction_energy_kcal(result), Some(*energy));
                from_search(doc, &reaction, result, assessed, *energy, names, *unit)
            }
            Source::Endpoints {
                level,
                gibbs,
                frames,
            } => {
                let batch = EndpointResult {
                    totals: Totals {
                        level: Level::from_doc(level),
                        energy: *energy,
                        gibbs: *gibbs,
                    },
                    frames: frames.clone(),
                };
                from_endpoints(doc, &reaction, &batch, names, *unit)
            }
        };
        assert_eq!(
            serde_json::to_string(&actual).unwrap(),
            serde_json::to_string(self.fresh.as_ref().unwrap()).unwrap()
        );
        actual
    }

    fn commit(&self, mut doc: Document, case: &str) {
        let before = self.before.clone();
        let edit = transaction::prepare_edit(&mut doc, before.clone(), |doc, before| {
            if let Some(arrow) = self.row_arrow {
                transaction::reconcile_with_reaction_row(doc, before, arrow)
            } else {
                transaction::reconcile(doc, before)
            }
        })
        .unwrap();
        let mut history = History::default();
        assert!(edit.commit(&mut doc, &mut history, false).recorded);
        assert_native_json(&doc, captured(case));
        assert!(history.undo(&mut doc));
        assert_eq!(doc, before);
        assert!(!history.can_undo());
    }
}

fn captured(case: &str) -> &str {
    CAPTURE
        .lines()
        .find_map(|line| {
            let (name, json) = line.split_once('\t')?;
            (name == case).then_some(json)
        })
        .unwrap()
}

fn assert_native_json(doc: &Document, expected: &str) {
    let mut native = doc.current();
    let captured: Document = serde_json::from_str(expected).unwrap();
    // macOS and Linux text measurement can shift captions and labels by
    // about 0.4 units. Only their positions may differ by up to one unit.
    for (text, expected) in native.annotations.iter_mut().zip(&captured.annotations) {
        assert_eq!(text.id, expected.id);
        assert!((text.position.x - expected.position.x).abs() <= 1.);
        assert!((text.position.y - expected.position.y).abs() <= 1.);
        text.position = expected.position;
    }
    let actual = serde_json::to_string(&native).unwrap();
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

fn replay_refresh(case: &str) {
    let replay = Replay::read(case);
    let mut doc = replay.staged.as_ref().unwrap().clone();
    let recipe = replay.recipe.as_ref().unwrap();
    assert!(linked_reaction(&doc, recipe.arrow).is_some());
    let fresh = replay.build_profile();
    assert!(!refresh_arrow(&mut doc, fresh));
    replay.commit(doc, case);
}

#[test]
fn rerun_refresh_preserves_authored_profile_edits() {
    replay_refresh("rerun");
}

#[test]
fn profile_follows_the_endpoint_energy_batch() {
    replay_refresh("endpoint-batch");
}

#[test]
fn refresh_skips_a_stale_profile_source() {
    replay_refresh("stale-source");
}

#[test]
fn refresh_keeps_the_scheme_with_the_same_first_arrow() {
    replay_refresh("scheme-refusal");
}

#[test]
fn irc_sampled_profile_matches_desktop_placement() {
    let case = "irc-sampled";
    let replay = Replay::read(case);
    let original: Document = serde_json::from_str(captured(case)).unwrap();
    // Placement is a separate edit. Use the desktop's frame, then insert the
    // library-built profile to verify the native figure and sample data.
    let mut graphic = original.graphics.into_iter().next().unwrap();
    graphic.energy_profile = Some(Box::new(replay.build_profile()));
    let mut doc = replay.before.clone();
    doc.graphics.push(graphic);
    replay.commit(doc, case);
}

#[test]
fn result_replacement_relinks_only_the_linked_mo_diagram() {
    let case = "mo-relink";
    let replay = Replay::read(case);
    let mut doc = replay.staged.as_ref().unwrap().clone();
    let mo = replay.mo.as_ref().unwrap();
    let result_key = crate::science::result_key(&doc.science.results.last().unwrap().result);
    assert_eq!(result_key, mo.result_key);
    OrbitalRefresh {
        columns: mo.columns.clone(),
        alpha_gap: mo.alpha_gap,
    }
    .relink(&mut doc, &mo.atoms, &result_key);
    replay.commit(doc, case);
}
fn figure(steps: usize, energy: f64) -> EnergyProfile {
    let mut states = vec![state(Kind::Reactant, "R".into(), 0.)];
    let mut path = Vec::new();
    for index in 0..steps {
        states.push(state(
            Kind::TransitionState,
            format!("TS{}‡", index + 1),
            20.,
        ));
        states.push(state(
            if index + 1 == steps {
                Kind::Product
            } else {
                Kind::Intermediate
            },
            "P".into(),
            energy,
        ));
        path.push(EnergyProfileStep {
            unresolved: false,
            from: index * 2,
            to: index * 2 + 2,
            transition: Some(index * 2 + 1),
            source: None,
            source_key: (index > 0).then(|| "b".repeat(64)),
            irc: vec![],
        });
    }
    EnergyProfile::new(7, "a".repeat(64), "GFN2-xTB".into(), states, path)
}

#[test]
fn single_arrow_refresh_cannot_replace_a_scheme_with_the_same_first_arrow() {
    let mut doc = Document::default();
    for (index, profile) in [figure(1, -3.), figure(2, -8.)].into_iter().enumerate() {
        doc.graphics.push(Graphic::energy_profile(
            index as u64 + 1,
            Point::new(0., 0.),
            Point::new(100., 100.),
            profile,
            Default::default(),
        ));
    }
    let scheme = doc.graphics[1].clone();
    refresh_arrow(&mut doc, figure(1, -5.));
    assert_eq!(
        doc.graphics[0]
            .energy_profile
            .as_deref()
            .unwrap()
            .states
            .last()
            .unwrap()
            .energy_kcal,
        -5.
    );
    assert_eq!(doc.graphics[1], scheme);
}
