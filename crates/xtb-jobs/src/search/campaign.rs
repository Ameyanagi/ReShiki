//! Two independent searches, followed by primary-model relaxation of every
//! secondary minimum. Only primary-model energies ever enter the final hull.
use super::{
    Candidate, Composition, Report, SearchModel, Structure, geometry, matching, rank, workers,
};
use crate::{Failure, periodic::CellStop};
use reshiki_xtb_worker::client::Cancel;
use serde::Serialize;
use std::{path::Path, time::Instant};

#[derive(Debug, Serialize)]
pub struct Campaign {
    primary_attempts: usize,
    secondary_model: String,
    secondary_weights_sha256: Option<String>,
    secondary_seed: u64,
    secondary_attempts: usize,
    refinements: usize,
    refinement_evaluations: usize,
    converged: usize,
    additional_minima: usize,
}

#[derive(Debug, Serialize)]
pub struct Refinement {
    pub secondary_id: usize,
    pub retained_id: Option<usize>,
    pub status: &'static str,
    stop: CellStop,
    evaluations: usize,
    steps: usize,
    #[serde(flatten)]
    input: crate::periodic::InputResponse,
    primary_energy_ev_per_atom: f64,
    fmax_ev_per_ang: f64,
    stress_max_gpa: f64,
}

/// Secondary IDs are offset by the number of primary attempts, including failures.
/// Return the index of the matching family. A later candidate can replace its winner.
fn admit(minima: &mut Vec<Candidate>, candidate: Candidate) -> usize {
    if let Some(index) = minima
        .iter()
        .position(|old| matching::equivalent(&old.structure, &candidate.structure))
    {
        if candidate.preferred_over(&minima[index]) {
            minima[index] = candidate;
        }
        index
    } else {
        minima.push(candidate);
        minima.len() - 1
    }
}

pub fn combine(
    exe: &Path,
    composition: &Composition,
    model: &SearchModel,
    mut primary: Report,
    secondary: Report,
    cancel: &Cancel,
) -> Result<(Report, Vec<Refinement>), Failure> {
    let start = Instant::now();
    let (name, sha) = model.identity();
    if name != primary.model
        || sha != primary.weights_sha256.as_deref()
        || primary.model == secondary.model
        || primary.elements != secondary.elements
        || primary.atom_counts != secondary.atom_counts
        || composition.symbols() != primary.elements
        || composition.variable != primary.variable_composition
    {
        return Err(Failure::Other(
            "Incompatible crystal searches or primary model".into(),
        ));
    }
    let mut info = Campaign {
        primary_attempts: primary.attempts,
        secondary_model: secondary.model,
        secondary_weights_sha256: secondary.weights_sha256,
        secondary_seed: secondary.options.seed,
        secondary_attempts: secondary.attempts,
        refinements: secondary.candidates.len(),
        refinement_evaluations: 0,
        converged: 0,
        additional_minima: 0,
    };
    let size = primary.candidates.len();
    let mut refinements = Vec::with_capacity(info.refinements);
    let mut families = Vec::with_capacity(info.refinements);
    workers::with_workers(
        exe,
        model,
        &primary.options,
        info.refinements,
        cancel,
        |workers| {
            // Bound in-flight geometry copies and consume replies deterministically.
            for chunk in secondary.candidates.chunks(primary.options.population) {
                let replies = chunk
                    .iter()
                    .map(|c| workers.submit(c.structure.clone()))
                    .collect::<Result<Vec<_>, _>>()?;
                for (source, reply) in chunk.iter().zip(replies) {
                    let crate::periodic::Relaxed {
                        frame,
                        input,
                        stop,
                        evaluations,
                        backend,
                    } = reply
                        .recv()
                        .map_err(|_| Failure::crashed("Missing crystal refinement result"))??;
                    info.refinement_evaluations += evaluations;
                    let energy = frame.energy_ev / source.structure.numbers.len() as f64;
                    let structure = Structure {
                        numbers: source.structure.numbers.clone(),
                        cell_ang: frame.cell_ang,
                        positions_ang: frame.positions_ang,
                    };
                    let mut row = Refinement {
                        secondary_id: source.id,
                        retained_id: None,
                        status: "unconverged",
                        stop,
                        evaluations,
                        steps: frame.step,
                        input,
                        primary_energy_ev_per_atom: energy,
                        fmax_ev_per_ang: frame.fmax_ev_per_ang,
                        stress_max_gpa: frame.stress_max_gpa,
                    };
                    let family = if stop == CellStop::AtomOverlap || !geometry::valid(&structure) {
                        row.status = "invalid_geometry";
                        None
                    } else if stop != CellStop::Converged {
                        None
                    } else {
                        info.converged += 1;
                        primary.missing_cells.remove(&structure.numbers);
                        Some(admit(
                            &mut primary.candidates,
                            Candidate {
                                id: info.primary_attempts + source.id,
                                species: source.species.clone(),
                                structure,
                                energy_ev_per_atom: energy,
                                formation_ev_per_atom: None,
                                above_hull_ev_per_atom: None,
                                fmax_ev_per_ang: frame.fmax_ev_per_ang,
                                stress_max_gpa: frame.stress_max_gpa,
                                backend,
                            },
                        ))
                    };
                    refinements.push(row);
                    families.push(family);
                }
            }
            Ok(())
        },
    )?;
    for (row, index) in refinements.iter_mut().zip(families) {
        if let Some(i) = index {
            let winner = primary.candidates[i].id;
            row.retained_id = Some(winner);
            row.status = if winner == info.primary_attempts + row.secondary_id {
                "retained"
            } else {
                "duplicate"
            };
        }
    }
    // Discard the single-model rankings. rank() regenerates all endpoint
    // and missing-cell messages from the final primary-model coverage.
    primary.warnings.clear();
    if info.refinements == 0 {
        primary
            .warnings
            .push("The secondary search returned no converged candidates.".into());
    } else if info.converged < info.refinements {
        primary.warnings.push(format!("Excluded {} secondary candidates after primary-model refinement. See refinements.jsonl.",info.refinements-info.converged));
    }
    for row in &mut primary.candidates {
        row.formation_ev_per_atom = None;
        row.above_hull_ev_per_atom = None;
    }
    primary.elemental_references = None;
    primary.attempts += info.secondary_attempts;
    primary.evaluations += secondary.evaluations + info.refinement_evaluations;
    info.additional_minima = primary.candidates.len() - size;
    primary.campaign = Some(info);
    rank(&mut primary, composition);
    primary.elapsed_seconds += secondary.elapsed_seconds + start.elapsed().as_secs_f64();
    Ok((primary, refinements))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crystal(id: usize, copies: usize, energy: f64) -> Candidate {
        Candidate {
            id,
            species: vec!["Au"; copies],
            structure: Structure {
                numbers: vec![79; copies],
                positions_ang: (0..copies).map(|i| [i as f64 * 3., 0., 0.]).collect(),
                cell_ang: [[3. * copies as f64, 0., 0.], [0., 3., 0.], [0., 0., 3.]],
            },
            energy_ev_per_atom: energy,
            formation_ev_per_atom: None,
            above_hull_ev_per_atom: None,
            backend: "test".into(),
            fmax_ev_per_ang: 0.,
            stress_max_gpa: 0.,
        }
    }

    #[test]
    fn equal_energy_repeats_prefer_the_smaller_cell_but_keep_a_lower_minimum() {
        let mut archive = vec![crystal(4, 2, -2.)];
        assert_eq!(admit(&mut archive, crystal(6, 1, -2.)), 0);
        assert_eq!(archive[0].id, 6);
        assert_eq!(admit(&mut archive, crystal(7, 2, -1.99)), 0);
        assert_eq!(archive[0].id, 6);
        assert_eq!(admit(&mut archive, crystal(8, 2, -2.01)), 0);
        assert_eq!(archive[0].id, 8);
        assert_eq!(archive.len(), 1);
    }
}
