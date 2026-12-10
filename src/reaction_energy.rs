//! Select independent endpoint minima and calculate a reaction's energy.

use crate::calculation_result::{CalcTask, JobConfig};
use crate::document::Document;
use crate::qcdata::{self, CalcResult, Frame, KCAL_PER_HARTREE};
use crate::science::{self, Freshness};
use crate::xtb_data::{Level, species::Species, ts::saved_search};
use std::sync::{Arc, Weak};

mod batch;
pub use batch::{Batch, Input, StartError, Step, StopReason};

const TEMPERATURE_K: f64 = 298.15;

/// The optimized endpoints remain valid reaction-energy evidence even if the
/// saddle was not verified. Older saves kept these same endpoints in the band.
pub fn reaction_energy_kcal(result: &CalcResult) -> Option<f64> {
    let hartree = saved_search(result)
        .and_then(|search| search.reaction_energy_hartree())
        .or_else(|| {
            let [reactant, .., product] = crate::xtb_data::ts::path_energies(result) else {
                return None;
            };
            Some(product - reactant)
        })?;
    let kcal = hartree * KCAL_PER_HARTREE;
    kcal.is_finite().then_some(kcal)
}

/// The saved Gibbs energy difference between optimized endpoints in kcal/mol.
pub fn reaction_gibbs_kcal(result: &CalcResult) -> Option<f64> {
    let delta = saved_search(result)?.reaction_gibbs_hartree()? * KCAL_PER_HARTREE;
    delta.is_finite().then_some(delta)
}

/// Electronic and optional Gibbs reaction energies in kcal/mol.
#[derive(Debug, PartialEq)]
pub struct Totals {
    pub level: Level,
    pub energy: f64,
    pub gibbs: Option<f64>,
}

/// Independently optimized endpoint geometries and their totals.
pub struct EndpointResult {
    pub totals: Totals,
    pub frames: [Vec<Arc<Frame>>; 2],
}

impl EndpointResult {
    /// Read the independent endpoints saved with a search.
    pub fn from_search(doc: &Document, result: &CalcResult) -> Option<Self> {
        let endpoints = saved_search(result)?.independent_endpoints.as_ref()?;
        let qcdata::Settings::Xtb(settings) = &result.settings else {
            return None;
        };
        let frames = endpoints.frames.each_ref().map(|side| {
            side.iter()
                .filter_map(|hash| doc.science.frame(hash).cloned())
                .collect()
        });
        Some(Self {
            totals: Totals {
                level: Level::of(settings),
                energy: endpoints.energy_kcal,
                gibbs: endpoints.gibbs_kcal,
            },
            frames,
        })
    }

    /// Group the exact optimized frame of each term by side, in species order.
    pub fn with_frames<'a>(
        totals: Totals,
        terms: impl IntoIterator<Item = (&'a Species, Option<&'a Arc<Frame>>)>,
    ) -> Option<Self> {
        let mut frames = [vec![], vec![]];
        for (species, frame) in terms {
            frames
                .get_mut(usize::from(species.product))?
                .push(Arc::clone(frame?));
        }
        Some(Self { totals, frames })
    }

    /// Record against the first source search still present in the drawing.
    /// The caller can supply earlier identities when the result has been copied.
    pub fn record_for_searches(
        &self,
        science: &mut science::Science,
        searches: &[Weak<CalcResult>],
    ) -> Result<(), String> {
        for source in searches.iter().filter_map(Weak::upgrade) {
            if science
                .results
                .iter()
                .any(|stored| Arc::ptr_eq(&source, &stored.result))
            {
                return self.record(science, &source);
            }
        }
        Ok(())
    }

    /// Save these energies and frame references alongside their source search.
    pub fn record(
        &self,
        science: &mut science::Science,
        source: &Arc<CalcResult>,
    ) -> Result<(), String> {
        science.record_independent_endpoints(
            source,
            self.totals.energy,
            self.totals.gibbs,
            self.frames.clone(),
        )
    }
}

/// Whether the terms describe whole drawn species or calculation-only H₂.
pub fn valid_species(doc: &Document, species: &[Species]) -> bool {
    species.iter().any(|s| !s.product)
        && species.iter().any(|s| s.product)
        && species.iter().all(|s| {
            s.coefficient > 0
                && s.multiplicity > 0
                && s.atoms.first().map_or_else(
                    || !s.product && s.charge == 0 && s.multiplicity == 1,
                    |&atom| {
                        let molecule = crate::molecule_names::component(doc, atom);
                        molecule.len() == s.atoms.len()
                            && molecule.iter().all(|id| s.atoms.contains(id))
                    },
                )
        })
}

/// Ordinary optimization settings for a species with its reviewed electronic state.
pub fn job_config(species: &Species, task: CalcTask, level: Level, threads: u32) -> JobConfig {
    JobConfig {
        task,
        method: level.method,
        charge: species.charge,
        unpaired: species.multiplicity - 1,
        solvent: level.solvent(),
        xtb68: false,
        accuracy: None,
        temperature_k: None,
        max_iterations: None,
        threads,
        tight: false,
        fixed: vec![],
        mlip_model: None,
        mlip_electronic: None,
    }
}

/// The neutral singlet H₂ supplied by the reaction conditions.
pub fn hydrogen_launch() -> science::Launch {
    science::Launch {
        frame: Arc::new(Frame {
            numbers: vec![1, 1],
            positions_angstrom: vec![[0., 0., 0.], [0.7767, 0., 0.]],
            isotopes: vec![],
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms: vec![],
        }),
        atoms: vec![None, None],
        baseline: String::new(),
    }
}

/// axtb's automatic rotational symmetry number for its detected point group.
fn point_group_symmetry(group: &str) -> Option<u32> {
    match group.to_ascii_lowercase().as_str() {
        "c1" | "cs" | "ci" | "cinfv" | "kh" => Some(1),
        "dinfh" => Some(2),
        "t" | "td" | "th" => Some(12),
        "o" | "oh" => Some(24),
        "i" | "ih" => Some(60),
        group => {
            let (family, suffix) = group.split_at_checked(1)?;
            let order: u32 = suffix
                .trim_end_matches(|c: char| c.is_ascii_alphabetic())
                .parse()
                .ok()?;
            match family {
                "c" => Some(order),
                "d" => order.checked_mul(2),
                "s" => Some(order / 2),
                _ => None,
            }
        }
    }
}

/// Match both Calculate symmetry policies. For natural abundances the engine
/// reports the point group it detected. Isotope-labelled jobs request a
/// geometry-based override because the engine's detection ignores isotopes.
pub fn matching_thermo(result: &CalcResult, frame: &Frame) -> bool {
    let (Some(thermo), Some(vibrations)) = (&result.thermo, &result.vibrations) else {
        return false;
    };
    let masses = &vibrations.masses_amu;
    if masses.len() != frame.numbers.len()
        || masses.iter().any(|mass| !mass.is_finite() || *mass <= 0.)
        || !frame.masses_amu.is_empty() && *masses != frame.masses_amu
    {
        return false;
    }
    let symmetry = if let Some(expected_masses) = science::isotope_masses(frame) {
        if masses != &expected_masses {
            return false;
        }
        let labels: Vec<_> = frame
            .numbers
            .iter()
            .enumerate()
            .map(|(index, &number)| {
                u32::from(number) * 1000
                    + u32::from(frame.isotopes.get(index).copied().unwrap_or(0))
            })
            .collect();
        Some(qcdata::vibrational::rotational_symmetry_number(
            &labels,
            &frame.positions_angstrom,
            masses,
        ))
    } else if frame.masses_amu.is_empty() {
        thermo.point_group.as_deref().and_then(point_group_symmetry)
    } else {
        None
    };
    (thermo.temperature_k - TEMPERATURE_K).abs() < 1e-6
        && (thermo.pressure_pa - 101_325.).abs() < 1e-3
        && (thermo.frequency_scale - 1.).abs() < 1e-12
        && (thermo.rotor_cutoff_cm1 - 50.).abs() < 1e-12
        && (thermo.imaginary_cutoff_cm1 - 20.).abs() < 1e-12
        && symmetry == Some(thermo.symmetry_number)
        && thermo.gibbs_correction_hartree.is_finite()
}

/// Keep the entire reaction on the selected level (method and solvent), with
/// unconstrained optimized minima. Threads do not change result eligibility.
pub fn matches_minimum(
    result: &CalcResult,
    frame: &Frame,
    species: &Species,
    task: CalcTask,
    level: Level,
) -> bool {
    matches_minimum_with_mlip(result, frame, species, task, level, None)
}

pub fn matches_minimum_with_mlip(
    result: &CalcResult,
    frame: &Frame,
    species: &Species,
    task: CalcTask,
    level: Level,
    mlip_model: Option<&str>,
) -> bool {
    let qcdata::Settings::Xtb(settings) = &result.settings else {
        return false;
    };
    optimized_at_level(result, frame, species, level, mlip_model)
        && settings.convergence
            == Some(if task == CalcTask::OptFreq {
                qcdata::Convergence::Tight
            } else {
                qcdata::Convergence::Normal
            })
        && (task != CalcTask::OptFreq || matching_thermo(result, frame))
}

/// Common chemistry and Hamiltonian checks. A scheme may reuse a Tight
/// electronic optimization even when no frequencies were requested with it.
fn optimized_at_level(
    result: &CalcResult,
    frame: &Frame,
    species: &Species,
    level: Level,
    mlip_model: Option<&str>,
) -> bool {
    let qcdata::Settings::Xtb(settings) = &result.settings else {
        return false;
    };
    let optimized = result.task == qcdata::Task::Optimize
        && result.status == qcdata::Status::Converged
        && result.energy_hartree.is_some_and(f64::is_finite);
    let mlip_matches = level.method != qcdata::XtbMethod::Mlip
        || mlip_model.is_some_and(|expected| {
            settings
                .mlip
                .as_ref()
                .is_some_and(|m| m.model_id == expected)
        });
    let settings_match = level.matches(settings)
        && mlip_matches
        && settings.conventions == qcdata::XtbConventions::Axtb
        && settings.electronic_temperature_k.is_none()
        && settings.accuracy.is_none()
        && settings.max_iterations.is_none()
        && settings.scf_retries.is_empty()
        && settings.fixed_atoms.is_empty();
    optimized
        && settings_match
        && frame.charge == species.charge
        && frame.multiplicity == species.multiplicity
}

fn eligible(
    view: &science::ResultView<'_>,
    species: &Species,
    task: CalcTask,
    level: Level,
    mlip_model: Option<&str>,
) -> bool {
    view.freshness == Freshness::Current
        && view.attachment.atoms.iter().flatten().count() == species.atoms.len()
        && species
            .atoms
            .iter()
            .all(|id| view.attachment.atoms.contains(&Some(*id)))
        && matches_minimum_with_mlip(
            &view.stored.result,
            view.frame,
            species,
            task,
            level,
            mlip_model,
        )
}

/// The newest eligible stored minimum for this species and calculation level.
pub fn reusable<'a>(
    doc: &'a Document,
    species: &Species,
    task: CalcTask,
    level: Level,
) -> Option<science::ResultView<'a>> {
    reusable_with_mlip(doc, species, task, level, None)
}

pub fn reusable_with_mlip<'a>(
    doc: &'a Document,
    species: &Species,
    task: CalcTask,
    level: Level,
    mlip_model: Option<&str>,
) -> Option<science::ResultView<'a>> {
    let &atom = species.atoms.first()?;
    science::results_for(doc, atom)
        .into_iter()
        .rev()
        .find(|view| eligible(view, species, task, level, mlip_model))
}

/// The scheme uses the same conservative eligibility rules as a single arrow.
/// A Tight optimization with frequencies is also a valid electronic-energy
/// input; asking for ΔE must not force a second optimization of that molecule.
pub fn scheme_reusable(
    doc: &Document,
    atoms: &[u64],
    charge: i32,
    multiplicity: u32,
    level: Level,
    frequencies: bool,
) -> Option<(Arc<Frame>, Arc<CalcResult>, science::Launch)> {
    scheme_reusable_with_mlip(doc, atoms, charge, multiplicity, level, None, frequencies)
}

pub fn scheme_reusable_with_mlip(
    doc: &Document,
    atoms: &[u64],
    charge: i32,
    multiplicity: u32,
    level: Level,
    mlip_model: Option<&str>,
    frequencies: bool,
) -> Option<(Arc<Frame>, Arc<CalcResult>, science::Launch)> {
    let species = Species {
        atoms: atoms.to_vec(),
        coefficient: 1,
        product: false,
        charge,
        multiplicity,
    };
    science::results_for(doc, *atoms.first()?)
        .into_iter()
        .rev()
        .find(|view| {
            eligible(view, &species, CalcTask::OptFreq, level, mlip_model)
                && view.stored.result.vibrations.as_ref().is_some_and(|v| {
                    v.frequencies_cm1
                        .iter()
                        .all(|frequency| frequency.is_finite() && *frequency >= -20.)
                })
                || !frequencies && eligible(view, &species, CalcTask::Optimize, level, mlip_model)
                || !frequencies
                    && view.freshness == Freshness::Current
                    && view.attachment.atoms.iter().flatten().count() == species.atoms.len()
                    && species
                        .atoms
                        .iter()
                        .all(|id| view.attachment.atoms.contains(&Some(*id)))
                    && matches!(&view.stored.result.settings, qcdata::Settings::Xtb(settings)
                        if settings.convergence == Some(qcdata::Convergence::Tight))
                    && optimized_at_level(
                        &view.stored.result,
                        view.frame,
                        &species,
                        level,
                        mlip_model,
                    )
        })
        .and_then(|view| {
            Some((
                Arc::clone(view.frame),
                Arc::clone(&view.stored.result),
                science::Launch {
                    frame: Arc::clone(doc.science.frame(&view.attachment.frame)?),
                    atoms: view.attachment.atoms.clone(),
                    baseline: view.attachment.baseline.clone(),
                },
            ))
        })
}

/// Called immediately after ordinary storage. Only that newly stored result
/// can finish the active term, even if another eligible result exists.
pub fn newly_stored<'a>(
    doc: &'a Document,
    species: &Species,
    task: CalcTask,
    level: Level,
) -> Option<science::ResultView<'a>> {
    newly_stored_with_mlip(doc, species, task, level, None)
}

pub fn newly_stored_with_mlip<'a>(
    doc: &'a Document,
    species: &Species,
    task: CalcTask,
    level: Level,
    mlip_model: Option<&str>,
) -> Option<science::ResultView<'a>> {
    let index = doc.science.results.len().checked_sub(1)?;
    science::results_for(doc, *species.atoms.first()?)
        .into_iter()
        .find(|view| view.index == index && eligible(view, species, task, level, mlip_model))
}

/// Weighted products minus reactants, in kcal/mol, at one calculation level.
pub fn totals<'a>(
    values: impl IntoIterator<Item = (&'a Species, &'a CalcResult)>,
    task: CalcTask,
    level: Level,
) -> Option<Totals> {
    let mut energy = 0.;
    let mut gibbs = (task == CalcTask::OptFreq).then_some(0.);
    for (species, result) in values {
        if result.status != qcdata::Status::Converged
            || !matches!(&result.settings, qcdata::Settings::Xtb(settings) if level.matches(settings))
        {
            return None;
        }
        let coefficient = f64::from(species.coefficient) * if species.product { 1. } else { -1. };
        let electronic = result.energy_hartree.filter(|e| e.is_finite())?;
        energy += coefficient * electronic;
        if let Some(total) = &mut gibbs {
            let correction = result.thermo.as_ref()?.gibbs_correction_hartree;
            *total += coefficient * (electronic + correction);
        }
    }
    let energy = energy * KCAL_PER_HARTREE;
    let gibbs = gibbs.map(|g| g * KCAL_PER_HARTREE);
    (energy.is_finite() && gibbs.is_none_or(f64::is_finite)).then_some(Totals {
        level,
        energy,
        gibbs,
    })
}

#[cfg(test)]
mod tests;
