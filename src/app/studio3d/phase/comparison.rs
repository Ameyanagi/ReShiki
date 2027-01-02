//! Attach a local stability.py report to the exact search that produced it.
use super::data::Diagram;
use serde::{Deserialize, Deserializer, de::Error};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct Comparison {
    pub primary: Scores,
    pub secondary: Option<Scores>,
    pub source: String,
    pub database_version: String,
}

#[derive(Debug, Clone)]
pub struct Scores {
    pub model: String,
    pub rows: HashMap<String, Score>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Score {
    #[serde(rename = "energy_ev_per_atom")]
    pub energy: f64,
    /// Distance above the combined candidate and reference hull, in meV/atom.
    #[serde(rename = "augmented_above_hull_mev_per_atom")]
    pub gap: f64,
    /// Signed difference from the reference-only hull, in meV/atom.
    #[serde(rename = "vs_fixed_hull_mev_per_atom")]
    pub vs_fixed: f64,
    #[serde(rename = "hull_lowering_mev_per_atom")]
    pub lowering: f64,
    #[serde(rename = "augmented_decomposition")]
    pub mixture: Vec<Component>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Component {
    #[serde(rename = "source", deserialize_with = "reference")]
    pub reference: bool,
    #[serde(deserialize_with = "identifier")]
    pub id: String,
    pub formula: String,
    pub fraction: f64,
}

fn reference<'de, D: Deserializer<'de>>(de: D) -> Result<bool, D::Error> {
    match String::deserialize(de)?.as_str() {
        "reference" => Ok(true),
        "candidate" => Ok(false),
        _ => Err(D::Error::custom(
            "Expected a candidate or reference component",
        )),
    }
}

fn identifier<'de, D: Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    match Value::deserialize(de)? {
        Value::Number(n) if n.is_u64() => Ok(n.to_string()),
        Value::String(s) if !s.trim().is_empty() => Ok(s.trim().to_owned()),
        _ => Err(D::Error::custom("Expected a numeric or nonempty text ID")),
    }
}

#[derive(Deserialize)]
struct Report {
    experiment: String,
    result_sha256: String,
    model: String,
    weights_sha256: String,
    reference_evaluator: Evaluator,
    elements: [String; 3],
    variable_composition: bool,
    source: String,
    database_version: String,
    compositions: Vec<Group>,
    candidates: Vec<Row>,
    cross_check: Option<CrossCheck>,
}

#[derive(Deserialize)]
struct Group {
    formula: String,
    references: Vec<Reference>,
}

#[derive(Deserialize)]
struct Reference {
    material_id: String,
}

#[derive(Deserialize)]
struct Evaluator {
    model: String,
    weights_sha256: String,
}

#[derive(Deserialize)]
struct CrossCheck {
    selection: String,
    count: usize,
    evaluator: Evaluator,
}

#[derive(Deserialize)]
struct Row {
    #[serde(deserialize_with = "identifier")]
    candidate_id: String,
    formula: String,
    #[serde(flatten)]
    primary: Score,
    // Partial checks lack combined scores. Decode only when all geometries were checked.
    cross_check: Option<Value>,
}

fn valid_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Scores {
    // parse() requires exactly one score for every ID in the immutable diagram.
    #[allow(clippy::indexing_slicing)]
    pub(super) fn score(&self, phase: &super::data::Phase) -> &Score {
        &self.rows[&phase.id]
    }

    fn validate(&self, formulas: &HashMap<(bool, &str), &str>) -> Result<(), String> {
        for (id, score) in &self.rows {
            // stability.py rounds distances of less than pymatgen's numerical tolerance to zero.
            if !score.energy.is_finite()
                || !score.gap.is_finite()
                || !score.vs_fixed.is_finite()
                || !score.lowering.is_finite()
                || score.gap < 0.
                || score.lowering < 0.
                || (score.gap - score.lowering - score.vs_fixed).abs() > 1e-3
            {
                return Err(format!(
                    "Inconsistent {} hull energies for candidate {id}.",
                    self.model
                ));
            }
            if !(1..=3).contains(&score.mixture.len()) {
                return Err(format!(
                    "Expected one to three {} mixture components for candidate {id}.",
                    self.model
                ));
            }
            let mut total = 0.;
            for (i, part) in score.mixture.iter().enumerate() {
                if !part.fraction.is_finite()
                    || part.fraction <= 0.
                    || formulas.get(&(part.reference, part.id.as_str())).copied()
                        != Some(part.formula.as_str())
                    || score
                        .mixture
                        .iter()
                        .take(i)
                        .any(|p| p.reference == part.reference && p.id == part.id)
                {
                    return Err(format!(
                        "Invalid {} mixture component {} for candidate {id}.",
                        self.model, part.id
                    ));
                }
                total += part.fraction;
            }
            if (total - 1.).abs() > 1e-6 {
                return Err(format!(
                    "Expected {} mixture fractions totaling 1 for candidate {id}.",
                    self.model
                ));
            }
        }
        Ok(())
    }
}

pub fn parse(d: &Diagram, bytes: &[u8]) -> Result<Comparison, String> {
    if bytes.len() > reshiki::qcread::MAX_FILE_BYTES {
        return Err("Comparison exceeds the Studio file size limit.".into());
    }
    let mut report: Report = serde_json::from_slice(bytes)
        .map_err(|e| format!("Choose a comparison JSON generated by stability.py ({e})."))?;
    if report.experiment != "search_stability" || !report.variable_composition {
        return Err("Choose a variable-composition report generated by stability.py.".into());
    }
    if report.result_sha256 != d.digest {
        return Err(
            "Result SHA-256 mismatch. Open the exact search file used by stability.py.".into(),
        );
    }
    if report.elements != d.elements
        || report.model != d.model
        || report.reference_evaluator.model != d.model
        || !valid_hash(&report.weights_sha256)
        || d.weights_sha256.as_ref() != Some(&report.weights_sha256)
        || report.reference_evaluator.weights_sha256 != report.weights_sha256
    {
        return Err("Comparison elements, model or weights differ from the open search.".into());
    }
    if report.source.trim().is_empty() || report.database_version.trim().is_empty() {
        return Err("Comparison needs a reference source and database version.".into());
    }

    let mut primary = Scores {
        model: report.model,
        rows: HashMap::new(),
    };
    let mut secondary = None;
    if let Some(check) = report.cross_check
        && check.selection == "all"
        && check.count == report.candidates.len()
        && report.candidates.iter().all(|row| {
            row.cross_check.as_ref().is_some_and(|value| {
                [
                    "energy_ev_per_atom",
                    "vs_fixed_hull_mev_per_atom",
                    "augmented_decomposition",
                    "augmented_above_hull_mev_per_atom",
                    "hull_lowering_mev_per_atom",
                ]
                .iter()
                .all(|key| !value[*key].is_null())
            })
        })
    {
        let model = check.evaluator.model;
        if model.trim().is_empty()
            || model == primary.model
            || !valid_hash(&check.evaluator.weights_sha256)
        {
            return Err(
                "The complete cross-check needs a distinct model and valid weights SHA-256.".into(),
            );
        }
        secondary = Some(Scores {
            model,
            rows: HashMap::new(),
        });
    }

    // Pymatgen may reorder elements or use molecular formulas like O2. Check
    // labels against the report's own IDs, never against Studio's display order.
    let mut formulas = HashMap::new();
    for group in &report.compositions {
        for r in &group.references {
            if r.material_id.trim().is_empty()
                || group.formula.trim().is_empty()
                || formulas
                    .insert((true, r.material_id.as_str()), group.formula.as_str())
                    .is_some()
            {
                return Err("Comparison has empty or duplicate reference identities.".into());
            }
        }
    }
    let mut energies: HashMap<_, _> = d
        .points
        .iter()
        .flat_map(|p| &p.candidates)
        .map(|phase| (phase.id.as_str(), phase.energy))
        .collect();
    for row in &mut report.candidates {
        let id = &row.candidate_id;
        let Some(energy) = energies.remove(id.as_str()) else {
            return Err(format!("Unknown or duplicate comparison candidate {id}."));
        };
        if (energy - row.primary.energy).abs() > 1e-10 || row.formula.trim().is_empty() {
            return Err(format!(
                "Check the energy and formula for comparison candidate {id}."
            ));
        }
        formulas.insert((false, id.as_str()), row.formula.as_str());
        primary.rows.insert(id.clone(), row.primary.clone());
        if let (Some(scores), Some(value)) = (&mut secondary, row.cross_check.take()) {
            if value.get("model").and_then(Value::as_str) != Some(&scores.model) {
                return Err(format!("Cross-check model mismatch for candidate {id}."));
            }
            let score = serde_json::from_value(value)
                .map_err(|e| format!("Invalid cross-check for candidate {id} ({e})."))?;
            scores.rows.insert(id.clone(), score);
        }
    }
    if !energies.is_empty() {
        return Err(format!(
            "Comparison is missing {} search candidates. Regenerate it for the full result.",
            energies.len()
        ));
    }
    primary.validate(&formulas)?;
    if let Some(scores) = &secondary {
        scores.validate(&formulas)?;
    }
    Ok(Comparison {
        primary,
        secondary,
        source: report.source,
        database_version: report.database_version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> (Diagram, Value) {
        let weights = "a".repeat(64);
        let candidate = |id: Value, energy: f64| {
            json!({
                "id": id, "species": ["O"], "energy_ev_per_atom":energy,
                "cell_ang":[[4,0,0],[0,4,0],[0,0,4]], "positions_ang":[[0,0,0]]
            })
        };
        let input = json!({
            "model":"primary", "weights_sha256":weights, "elements":["Li","Al","O"],
            "variable_composition":true,
            "candidates":[candidate(json!(1), -5.),candidate(json!("beta"), -4.95)]
        });
        let diagram = Diagram::parse(&input.to_string()).unwrap();
        let score = |id: Value, energy: f64, gap: f64| {
            json!({
                "candidate_id":id, "formula":"O2", "energy_ev_per_atom":energy,
                "augmented_above_hull_mev_per_atom":gap, "vs_fixed_hull_mev_per_atom":gap-30.,
                "hull_lowering_mev_per_atom":30.,
                "augmented_decomposition":[{"source":"candidate","id":1,"formula":"O2","fraction":1.}],
                "cross_check":{
                    "model":"second","energy_ev_per_atom":-6.+gap/1000.,
                    "augmented_above_hull_mev_per_atom":gap+100., "vs_fixed_hull_mev_per_atom":gap+100.,
                    "hull_lowering_mev_per_atom":0.,
                    "augmented_decomposition":[{"source":"reference","id":"mp-1","formula":"O2","fraction":1.}]
                }
            })
        };
        let report = json!({
            "experiment":"search_stability", "model":"primary", "weights_sha256":weights,
            "result_sha256":diagram.digest, "elements":diagram.elements, "variable_composition":true,
            "source":"synthetic", "database_version":"test",
            "reference_evaluator":{"model":"primary", "weights_sha256":weights},
            "cross_check":{"selection":"all", "count":2,
                "evaluator":{"model":"second", "weights_sha256":"b".repeat(64)}},
            "compositions":[{"formula":"O2","references":[{"material_id":"mp-1"}]}],
            "candidates":[score(json!("beta"), -4.95, 50.),score(json!(1), -5., 0.)]
        });
        (diagram, report)
    }

    #[test]
    fn complete_cross_check_keeps_model_scales_and_ids_separate() {
        let (diagram, report) = fixture();
        let comparison = parse(&diagram, report.to_string().as_bytes()).unwrap();
        let primary = comparison.primary;
        assert_eq!(primary.model, "primary");
        assert_eq!(primary.rows["1"].vs_fixed, -30.);
        assert_eq!(primary.rows["beta"].gap, 50.);
        assert_eq!(primary.rows["beta"].lowering, 30.);
        assert!(!primary.rows["beta"].mixture[0].reference);
        let secondary = comparison.secondary.unwrap();
        assert_eq!(secondary.model, "second");
        assert_eq!(secondary.rows.len(), 2);
        assert_eq!(secondary.rows["1"].energy, -6.);
        assert_eq!(secondary.rows["beta"].gap, 150.);
        assert!(secondary.rows["1"].mixture[0].reference);
        assert_eq!(secondary.rows["1"].mixture[0].id, "mp-1");
    }

    #[test]
    fn incomplete_cross_check_preserves_primary() {
        let (diagram, original) = fixture();
        for (path, value) in [
            ("/cross_check", Value::Null),
            ("/cross_check/selection", json!("explicit")),
            ("/cross_check/count", json!(1)),
            ("/candidates/0/cross_check", Value::Null),
            ("/candidates/1/cross_check/energy_ev_per_atom", Value::Null),
            (
                "/candidates/1/cross_check/augmented_decomposition",
                Value::Null,
            ),
        ] {
            let mut report = original.clone();
            *report.pointer_mut(path).unwrap() = value;
            let comparison = parse(&diagram, report.to_string().as_bytes()).unwrap();
            assert!(comparison.secondary.is_none(), "{path}");
            assert_eq!(comparison.primary.rows.len(), 2);
        }
    }

    #[test]
    fn rejects_other_results_and_missing_or_inconsistent_scores() {
        let (diagram, original) = fixture();
        for (path, value) in [
            ("/result_sha256", json!("e".repeat(64))),
            ("/reference_evaluator/model", json!("other")),
            ("/weights_sha256", json!("c".repeat(64))),
            ("/elements/1", json!("Au")),
            ("/candidates/0/candidate_id", json!("1")),
            ("/candidates/0/candidate_id", json!(47)),
            ("/candidates/0/energy_ev_per_atom", json!(0)),
            ("/candidates/0/augmented_above_hull_mev_per_atom", json!(-1)),
            ("/candidates/0/hull_lowering_mev_per_atom", json!(200)),
            (
                "/candidates/0/augmented_decomposition/0/fraction",
                json!(0.4),
            ),
            (
                "/candidates/0/augmented_decomposition/0/id",
                json!("unknown"),
            ),
            ("/candidates/0/cross_check/model", json!("wrong")),
        ] {
            let mut report = original.clone();
            *report.pointer_mut(path).unwrap() = value;
            assert!(
                parse(&diagram, report.to_string().as_bytes()).is_err(),
                "{path}"
            );
        }
        let mut report = original;
        report["candidates"].as_array_mut().unwrap().pop();
        let error = parse(&diagram, report.to_string().as_bytes()).unwrap_err();
        assert!(error.contains("missing 1"));
    }
}
