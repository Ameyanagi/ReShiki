//! Import a single-model search and construct its sampled ternary diagram.
use super::super::structure::{cross3, dot3, len3, lookup_atomic_number};
use reshiki::materials3d::TernaryHull;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone)]
pub struct Diagram {
    pub digest: String,
    pub weights_sha256: Option<String>,
    pub model: String,
    pub coverage: String,
    pub elements: [String; 3],
    pub points: Vec<CompositionPoint>,
    /// Pairs of point indices along the lower hull, including its perimeter.
    pub ties: Vec<[usize; 2]>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct CompositionPoint {
    pub formula: String,
    pub(super) counts: [usize; 3],
    pub fractions: [f64; 3],
    /// Lowest energy per atom first, preserving input order on ties.
    pub candidates: Vec<Phase>,
    /// One combination of lower-hull vertices at this ratio, weighted by atom fraction.
    pub mixture: Vec<(usize, f64)>,
}

#[derive(Debug, Clone)]
pub struct Phase {
    pub id: String,
    /// Short Hermann–Mauguin label and optional number supplied by the search.
    pub reported_group: Option<(String, Option<u16>)>,
    pub energy: f64,
    /// Distance above the sampled hull in meV/atom.
    pub gap: Option<f64>,
    /// Formation energy relative to the sampled elements in eV/atom.
    pub formation: Option<f64>,
    pub species: Vec<String>,
    pub cell: [[f64; 3]; 3],
    pub positions: Vec<[f64; 3]>,
}

#[derive(Deserialize)]
struct Report {
    weights_sha256: Option<String>,
    model: String,
    elements: [String; 3],
    variable_composition: bool,
    #[serde(default)]
    atom_counts: Vec<[usize; 3]>,
    experiment: Option<String>,
    #[serde(default)]
    warnings: Vec<String>,
    candidates: Vec<Candidate>,
}

#[derive(Deserialize)]
struct Candidate {
    id: Id,
    space_group_symbol: Option<String>,
    space_group_number: Option<i64>,
    energy_ev_per_atom: f64,
    formation_ev_per_atom: Option<f64>,
    above_hull_ev_per_atom: Option<f64>,
    species: Vec<String>,
    numbers: Option<Vec<u8>>,
    cell_ang: [[f64; 3]; 3],
    positions_ang: Vec<[f64; 3]>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Id {
    Number(u64),
    Text(String),
}

fn reduced(counts: [usize; 3]) -> [usize; 3] {
    let divisor = counts.into_iter().fold(0, |mut a, mut b| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    });
    counts.map(|n| n / divisor)
}

impl Diagram {
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > reshiki::qcread::MAX_FILE_BYTES {
            return Err("The search result exceeds the Studio file size limit.".into());
        }
        let Report {
            weights_sha256,
            model,
            elements,
            variable_composition,
            atom_counts,
            experiment,
            warnings,
            candidates,
        } = serde_json::from_str(text)
            .map_err(|e| format!("Invalid ternary search result: {e}"))?;
        if !variable_composition || model.trim().is_empty() || candidates.is_empty() {
            return Err(
                "Choose a variable-composition ternary search with a model and candidates.".into(),
            );
        }
        let mut numbers = Vec::with_capacity(3);
        for symbol in &elements {
            let Some(z) = lookup_atomic_number(symbol) else {
                return Err(format!("Unknown element {symbol:?} in the ternary search."));
            };
            if symbol.trim() != symbol || numbers.contains(&z) {
                return Err("A ternary search needs three distinct element symbols.".into());
            }
            numbers.push(z);
        }

        let structures = candidates.len();
        let mut max_atoms = 0;
        let mut planned = HashSet::new();
        for counts in atom_counts {
            if counts.iter().any(|&n| n > 256) || !(1..=256).contains(&counts.iter().sum::<usize>())
            {
                return Err("Invalid ternary atom counts in search plan.".into());
            }
            max_atoms = max_atoms.max(counts.iter().sum::<usize>());
            planned.insert(reduced(counts));
        }
        let mut ids = HashSet::new();
        let mut groups = BTreeMap::<[usize; 3], Vec<Phase>>::new();
        let mut atoms = 0;
        for row in candidates {
            let id = match row.id {
                Id::Number(n) => n.to_string(),
                Id::Text(s) => s.trim().to_owned(),
            };
            if id.is_empty() || !ids.insert(id.clone()) {
                return Err(format!("Empty or duplicate candidate ID {id:?}."));
            }
            let count = row.species.len();
            atoms += count;
            max_atoms = max_atoms.max(count);
            if atoms > reshiki::qcdata::MAX_TRAJECTORY_ATOMS {
                return Err("The search exceeds the Studio trajectory atom limit.".into());
            }
            if !(1..=256).contains(&count)
                || row.positions_ang.len() != count
                || row.numbers.as_ref().is_some_and(|v| v.len() != count)
                || !row
                    .positions_ang
                    .iter()
                    .flatten()
                    .all(|v| v.is_finite() && v.abs() <= 10_000.)
            {
                return Err(format!(
                    "Candidate {id} needs 1–256 atoms with valid Cartesian positions."
                ));
            }
            // Match Studio's crystal importer: a right-handed cell with face spacings ≥ 0.5 Å.
            let [a, b, c] = row.cell_ang;
            let normals = [cross3(b, c), cross3(c, a), cross3(a, b)];
            let volume = dot3(a, normals[0]);
            if !volume.is_finite()
                || volume < 1e-3
                || row.cell_ang.iter().any(|&v| len3(v) > 1_000.)
                || normals.iter().any(|&n| len3(n) > 2. * volume)
            {
                return Err(format!("Invalid unit cell for candidate {id}."));
            }
            if !row.energy_ev_per_atom.is_finite()
                || row.formation_ev_per_atom.is_some_and(|v| !v.is_finite())
                || row
                    .above_hull_ev_per_atom
                    .is_some_and(|v| !v.is_finite() || v < -1e-10)
            {
                return Err(format!(
                    "Invalid energy or distance above the hull for candidate {id}."
                ));
            }

            let mut counts = [0; 3];
            for (site, symbol) in row.species.iter().enumerate() {
                let Some(((_, z), count)) = elements
                    .iter()
                    .zip(&numbers)
                    .zip(&mut counts)
                    .find(|((e, _), _)| *e == symbol)
                else {
                    return Err(format!(
                        "Candidate {id} contains {symbol:?} outside this system."
                    ));
                };
                if row.numbers.as_ref().is_some_and(|v| v.get(site) != Some(z)) {
                    return Err(format!("Inconsistent atomic numbers for candidate {id}."));
                }
                *count += 1;
            }
            // Accept the compact symbols produced by spglib, including screw axes such
            // as P2_1/c. This checks the label's syntax, not symmetry of the geometry.
            let reported_group = row.space_group_symbol.and_then(|symbol| {
                let symbol = symbol.trim();
                let (lattice, axes) = symbol.split_at_checked(1)?;
                if !matches!(lattice, "P" | "A" | "B" | "C" | "I" | "F" | "R")
                    || !(1..=20).contains(&axes.len())
                    || !axes.chars().all(|c| "123456mabcden-_/ ".contains(c))
                    || !axes.ends_with(|c: char| c.is_ascii_alphanumeric())
                {
                    return None;
                }
                let number = row
                    .space_group_number
                    .filter(|n| (1..=230).contains(n))
                    .map(|n| n as u16);
                Some((symbol.to_owned(), number))
            });
            groups.entry(reduced(counts)).or_default().push(Phase {
                id,
                reported_group,
                energy: row.energy_ev_per_atom,
                gap: row.above_hull_ev_per_atom.map(|v| v * 1000.),
                formation: row.formation_ev_per_atom,
                species: row.species,
                cell: row.cell_ang,
                positions: row.positions_ang,
            });
        }

        let ratios = if planned.is_empty() {
            groups.len().to_string()
        } else {
            if groups.keys().any(|ratio| !planned.contains(ratio)) {
                return Err("A candidate composition is missing from the search plan.".into());
            }
            format!("{} of {}", groups.len(), planned.len())
        };
        let stage = match experiment.as_deref() {
            Some("pet_refinement") => "refined structures",
            Some("campaign_single_points") => "single points",
            _ => "structures",
        };
        let coverage = format!(
            "{ratios} compositions   ·   {structures} {stage}   ·   up to {max_atoms} atoms/cell"
        );
        let mut points = Vec::with_capacity(groups.len());
        for (counts, mut candidates) in groups {
            let total = counts.iter().sum::<usize>() as f64;
            let mut formula = String::new();
            for (symbol, n) in elements.iter().zip(counts) {
                if n > 0 {
                    formula.push_str(symbol);
                    if n > 1 {
                        formula.push_str(&n.to_string());
                    }
                }
            }
            candidates.sort_by(|a, b| a.energy.total_cmp(&b.energy));
            points.push(CompositionPoint {
                formula,
                counts,
                fractions: counts.map(|n| n as f64 / total),
                candidates,
                mixture: Vec::new(),
            });
        }
        let mut diagram = Self {
            digest: format!("{:x}", Sha256::digest(text.as_bytes())),
            weights_sha256,
            model,
            coverage,
            elements,
            points,
            warnings,
            ties: Vec::new(),
        };
        diagram.sampled_hull()?;
        Ok(diagram)
    }

    fn sampled_hull(&mut self) -> Result<(), String> {
        let mut missing = Vec::new();
        for (i, name) in self.elements.iter().enumerate() {
            if !self.points.iter().any(|p| p.fractions.get(i) == Some(&1.)) {
                missing.push(name.as_str());
            }
        }
        if !missing.is_empty() {
            self.warnings.push(format!(
                "Sampled hull unavailable. Missing elemental candidates for {}.",
                missing.join(", ")
            ));
            for phase in self.points.iter_mut().flat_map(|p| &mut p.candidates) {
                phase.formation = None;
                phase.gap = None;
            }
            return Ok(());
        }
        let hull = TernaryHull::build(
            self.points
                .iter()
                .map(|p| p.candidates.first().map(|s| (p.counts, s.energy)))
                .collect::<Option<Vec<_>>>()
                .ok_or("Missing structures for a composition.")?,
        )
        .ok_or("Energies exceed the range of the sampled hull.")?;
        self.ties = hull.ties;
        let mut mismatch = false;
        for (point, sample) in self.points.iter_mut().zip(hull.samples) {
            for phase in &mut point.candidates {
                let (formation, above) = sample.distances(phase.energy);
                let gap = above * 1000.;
                if !formation.is_finite() || !gap.is_finite() {
                    return Err("Energies exceed the range of the sampled hull.".into());
                }
                mismatch |= phase
                    .formation
                    .is_some_and(|v| (v - formation).abs() > 1e-6)
                    || phase.gap.is_some_and(|v| (v - gap).abs() > 1e-3);
                phase.formation = Some(formation);
                phase.gap = Some(gap);
            }
            point.mixture = sample.mixture;
        }
        if mismatch {
            self.warnings.push("Saved hull values differ from the imported energies. Showing the recomputed sampled hull.".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn candidate(id: u64, species: &[&str], energy: f64) -> Value {
        let positions = (0..species.len())
            .map(|i| [i as f64, 0., 0.])
            .collect::<Vec<_>>();
        json!({
            "id": id,
            "energy_ev_per_atom": energy,
            "species": species,
            "positions_ang": positions,
            "cell_ang": [[8, 0, 0], [0, 8, 0], [0, 0, 8]],
        })
    }

    fn report() -> Value {
        json!({
            "elements": ["Li", "Al", "O"],
            "variable_composition": true,
            "model": "test",
            "candidates": [
                candidate(1, &["Li"], -1.),
                candidate(2, &["Al"], -2.),
                candidate(3, &["O","O"], -3.),
            ],
        })
    }

    #[test]
    fn reported_symmetry_is_optional_display_metadata() {
        let mut input = report();
        input["candidates"][0]["space_group_symbol"] = json!(" P2_1/c ");
        input["candidates"][0]["space_group_number"] = json!(231);
        input["candidates"][1]["space_group_symbol"] = json!("Cmmm\nP1");
        input["candidates"][2]["space_group_number"] = json!(65);
        let d = Diagram::parse(&input.to_string()).unwrap();
        let groups = d
            .points
            .iter()
            .flat_map(|p| &p.candidates)
            .filter_map(|s| s.reported_group.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(groups, [&("P2_1/c".to_owned(), None)]);
    }

    #[test]
    fn groups_supercells_and_recomputes_all_polymorphs() {
        let mut input = report();
        let list = input["candidates"].as_array_mut().unwrap();
        list.extend([
            candidate(4, &["Li", "Al"], -2.5),
            candidate(5, &["Li", "O"], -3.),
            candidate(6, &["Al", "O"], -3.5),
            candidate(7, &["Li", "Al", "O"], -2.5),
            candidate(8, &["O", "O", "Li", "Al", "Al", "Li"], -2.75),
            candidate(9, &["Li", "Al", "O"], -2.75),
        ]);
        list[7]["id"] = json!("family-8");
        list[7]["above_hull_ev_per_atom"] = json!(0.0);
        let d = Diagram::parse(&input.to_string()).unwrap();
        assert_eq!(d.points.len(), 7);
        assert_eq!(d.ties.len(), 9);
        let index = d.points.iter().position(|p| p.formula == "LiAlO").unwrap();
        assert!(!d.ties.iter().any(|edge| edge.contains(&index)));
        let center = &d.points[index];
        assert_eq!(center.fractions, [1. / 3.; 3]);
        assert_eq!(center.mixture.len(), 3);
        let mut mixed_energy = 0.;
        for &(index, share) in &center.mixture {
            assert!((share - 1. / 3.).abs() < 1e-10);
            mixed_energy += d.points[index].candidates[0].energy * share;
        }
        assert!((mixed_energy + 3.).abs() < 1e-10);
        let phases = &center.candidates;
        assert_eq!(
            phases.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["family-8", "9", "7"]
        );
        assert_eq!(phases[0].species.len(), 6);
        assert!((phases[0].formation.unwrap() + 0.75).abs() < 1e-9);
        assert!((phases[0].gap.unwrap() - 250.).abs() < 1e-8);
        assert!((phases[2].gap.unwrap() - 500.).abs() < 1e-8);
        assert_eq!(d.warnings.len(), 1);
    }

    #[test]
    fn coplanar_face_has_no_diagonal() {
        let mut input = report();
        input["candidates"].as_array_mut().unwrap().extend([
            candidate(4, &["Li", "O"], -3.),
            candidate(5, &["Al", "O"], -3.5),
        ]);
        let d = Diagram::parse(&input.to_string()).unwrap();
        let mut edges: Vec<_> = d
            .ties
            .iter()
            .map(|&pair| {
                let mut names = pair.map(|i| d.points[i].formula.as_str());
                names.sort();
                names
            })
            .collect();
        edges.sort();
        assert_eq!(
            edges,
            [
                ["Al", "AlO"],
                ["Al", "Li"],
                ["AlO", "LiO"],
                ["AlO", "O"],
                ["Li", "LiO"],
                ["LiO", "O"],
            ]
        );
    }

    #[test]
    fn absent_elements_clear_saved_metrics_without_losing_structures() {
        let mut input = report();
        input["warnings"] = json!(["Partial search"]);
        input["candidates"].as_array_mut().unwrap().pop();
        input["candidates"][0]["above_hull_ev_per_atom"] = json!(0.0);
        input["candidates"][0]["formation_ev_per_atom"] = json!(0.0);
        let d = Diagram::parse(&input.to_string()).unwrap();
        assert_eq!(d.points.len(), 2);
        assert!(d.ties.is_empty());
        assert_eq!(d.warnings[0], "Partial search");
        assert!(d.warnings[1].contains("for O"));
        assert!(
            d.points
                .iter()
                .all(|p| p.candidates[0].gap.is_none() && p.candidates[0].formation.is_none())
        );
    }

    #[test]
    fn rejects_invalid_ternary_records() {
        for (path, invalid) in [
            ("/elements", json!(["Li", "Al"])),
            ("/elements/1", json!("Li")),
            ("/elements/1", json!("Xx")),
            ("/variable_composition", json!(false)),
            ("/candidates", json!([])),
            ("/candidates/1/id", json!("1")),
            ("/candidates/0/species/0", json!("Na")),
            ("/candidates/0/positions_ang", json!([])),
            ("/candidates/0/cell_ang/2/2", json!(0)),
            ("/candidates/0/cell_ang/2/2", json!(-5)),
            ("/candidates/0/cell_ang/2/2", json!(0.2)),
            ("/candidates/0/energy_ev_per_atom", json!(null)),
            ("/candidates/0", candidate(1, &["Li"; 257], -1.)),
        ] {
            let mut input = report();
            *input.pointer_mut(path).unwrap() = invalid;
            assert!(Diagram::parse(&input.to_string()).is_err(), "{path}");
        }
        let mut input = report();
        input["candidates"][0]["above_hull_ev_per_atom"] = json!(-0.1);
        assert!(Diagram::parse(&input.to_string()).is_err());
        assert!(Diagram::parse(&input.to_string().replace("-0.1", "1e999")).is_err());
    }
}
