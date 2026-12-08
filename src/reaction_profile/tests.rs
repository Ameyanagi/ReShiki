use super::*;
use crate::reaction_energy::reaction_energy_kcal;
use crate::xtb_data::{arrow::reaction_label, ts::assess_result};
use serde::Deserialize;

const INPUTS: &str = include_str!("tests/desktop-profile-inputs.jsonl");

#[derive(Deserialize)]
struct Replay {
    before: Document,
    staged: Option<Document>,
    recipe: SearchRecipe,
    fresh: EnergyProfile,
}

#[derive(Deserialize)]
struct SearchRecipe {
    arrow: u64,
    result: usize,
    barrier: Option<f64>,
    energy: f64,
    unit: EnergyUnit,
}

#[test]
fn saved_search_builders_match_the_desktop() {
    for case in ["rerun", "stale-source", "scheme-refusal", "irc-sampled"] {
        let prefix = format!(r#"{{"case":"{case}","#);
        let input = INPUTS
            .lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap();
        let replay: Replay = serde_json::from_str(input).unwrap();
        let doc = replay.staged.as_ref().unwrap_or(&replay.before);
        let SearchRecipe {
            arrow,
            result,
            barrier,
            energy,
            unit,
        } = replay.recipe;
        let reaction = reactions::preview(doc, arrow).unwrap();
        let result = &doc.science.results[result].result;
        assert_eq!(assess_result(result, None).refined_kcal, barrier, "{case}");
        assert_eq!(reaction_energy_kcal(result), Some(energy), "{case}");
        let names = reaction_label(doc, Some(&reaction), |_| None).endpoint_names();
        let actual = from_search(doc, &reaction, result, barrier, energy, names, unit).unwrap();
        assert_eq!(
            serde_json::to_string(&actual).unwrap(),
            serde_json::to_string(&replay.fresh).unwrap(),
            "{case}"
        );
    }
}
