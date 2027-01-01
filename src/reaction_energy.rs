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

/// A reactant's optimized frame and the drawing atom of each frame atom.
pub type ReactantFrame = (Arc<Frame>, Vec<Option<u64>>);

/// Electronic and optional Gibbs reaction energies in kcal/mol.
#[derive(Clone, Debug, PartialEq)]
pub struct Totals {
    pub level: Level,
    pub energy: f64,
    pub gibbs: Option<f64>,
    /// The separated reactants' electronic energy and Gibbs free energy
    /// (hartree): the zero a 2→2 barrier is measured from. Not saved with
    /// a search's independent endpoints.
    pub reactants: Option<(f64, Option<f64>)>,
}

/// Independently optimized endpoint geometries and their totals.
#[derive(Clone)]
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
                reactants: None,
            },
            frames,
        })
    }

    /// The separated species saved with a 2→2 search.
    pub fn saved_separated(doc: &Document, search: &CalcResult) -> Option<Self> {
        let reactants = saved_reactants(search)?;
        let mut saved = Self::from_search(doc, search)?;
        saved.totals.reactants = Some(reactants);
        Some(saved)
    }

    /// Saves a 2→2 search's separated species with it: the reactants its
    /// barrier is measured from and the reaction energy, so a reopened card
    /// reads both as before.
    pub fn record_separated(
        self,
        science: &mut science::Science,
        search: &Arc<CalcResult>,
    ) -> Result<(), String> {
        let Some(saved) = self
            .totals
            .reactants
            .and_then(|reactants| science.record_separated_reactants(search, reactants))
        else {
            return Ok(());
        };
        // An electronic search saves no ΔG, even beside Opt+Freq species.
        let free_energy = saved_search(&saved).is_some_and(|search| search.free_energy);
        science.record_independent_endpoints(
            &saved,
            self.totals.energy,
            self.totals.gibbs.filter(|_| free_energy),
            self.frames,
        )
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

impl Totals {
    /// A 2→2 search's barrier from these separated reactants, ΔE‡ and ΔG‡
    /// in kcal/mol; none when the saddle is at another method or solvent.
    pub fn separated_barrier(&self, search: &CalcResult) -> Option<(f64, Option<f64>)> {
        let qcdata::Settings::Xtb(settings) = &search.settings else {
            return None;
        };
        if !self.level.matches(settings) {
            return None;
        }
        separated_barrier(search, self.reactants?)
    }
}

/// Whether a batch has the species saved with a search: each molecule, by
/// its drawing atoms and elements, in its own charge and multiplicity.
/// Equal totals can hide a product pair in other states.
pub fn same_species(saved: &[Vec<Arc<Frame>>; 2], batch: &[Vec<Arc<Frame>>; 2]) -> bool {
    let species = |frames: &[Vec<Arc<Frame>>; 2]| {
        frames.each_ref().map(|side| {
            let mut species: Vec<_> = side
                .iter()
                .map(|frame| {
                    let mut atoms = frame.drawing_atoms.clone();
                    let mut numbers = frame.numbers.clone();
                    atoms.sort_unstable();
                    numbers.sort_unstable();
                    (atoms, numbers, frame.charge, frame.multiplicity)
                })
                .collect();
            species.sort_unstable();
            species
        })
    };
    species(saved) == species(batch)
}

/// The newest of `batches` (species and their energies, newest first) that
/// is a 2→2 search's separated reference: at its level, in the saddle's
/// electronic state by the reviewed charges and spins, with a Gibbs energy
/// when the search has one, and with the species saved with it, if any.
pub fn separated_batch<'a>(
    doc: &Document,
    search: &CalcResult,
    batches: impl IntoIterator<Item = (&'a [Species], EndpointResult)>,
) -> Option<EndpointResult> {
    let free_energy = saved_search(search)?.free_energy;
    let state = doc
        .science
        .frame(&search.frame)
        .map(|frame| (frame.charge, frame.multiplicity));
    let saved = EndpointResult::from_search(doc, search);
    batches
        .into_iter()
        .find(|(species, result)| {
            result.totals.separated_barrier(search).is_some()
                && result
                    .totals
                    .reactants
                    .is_some_and(|(_, gibbs)| !free_energy || gibbs.is_some())
                && crate::reactions::review::ts_state(
                    species,
                    crate::reactions::ts_plan::Side::Reactant,
                )
                .ok()
                    == state
                && saved
                    .as_ref()
                    .is_none_or(|saved| same_species(&saved.frames, &result.frames))
        })
        .map(|(_, result)| result)
}

/// After a species batch on `arrow`: each current 2→2 search there whose
/// separated reference, as `separated` gives it, differs from the one saved
/// with it, paired with that reference to save. `stale` says whether the
/// drawing has changed since a search ran. The desktop and the command line
/// both save these, so a reopened card reads the reference a profile drew.
pub fn separated_updates(
    doc: &Document,
    arrow: u64,
    stale: impl Fn(&Arc<CalcResult>) -> bool,
    separated: impl Fn(&CalcResult) -> Option<EndpointResult>,
) -> Vec<(&Arc<CalcResult>, EndpointResult)> {
    if !crate::xtb_data::arrow::current_plan(doc, arrow).is_ok_and(|plan| plan.shape == (2, 2)) {
        return Vec::new();
    }
    let previews = crate::reactions::Previews::new(doc);
    doc.science
        .results
        .iter()
        .filter_map(|stored| {
            let saved = crate::xtb_data::ts::saved_search_on(&previews, arrow, &stored.result)?;
            if stale(&stored.result) {
                return None;
            }
            let batch = separated(&stored.result)?;
            // Every species feeds the saved ΔE, a product alone too.
            let energies = saved
                .independent_endpoints
                .as_ref()
                .map(|saved| (saved.energy_kcal, saved.gibbs_kcal));
            let fresh = (
                batch.totals.energy,
                batch.totals.gibbs.filter(|_| saved.free_energy),
            );
            (saved.separated_reactants_hartree != batch.totals.reactants || energies != Some(fresh))
                .then_some((&stored.result, batch))
        })
        .collect()
}

/// The separated reactants saved with a 2→2 search (hartree); a
/// free-energy search's only with a Gibbs energy.
pub fn saved_reactants(search: &CalcResult) -> Option<(f64, Option<f64>)> {
    let saved = saved_search(search)?;
    saved
        .separated_reactants_hartree
        .filter(|&(_, gibbs)| !saved.free_energy || gibbs.is_some())
}

/// A 2→2 search's barrier from the reactants saved with it, ΔE‡ and ΔG‡
/// in kcal/mol.
pub fn saved_separated_barrier(search: &CalcResult) -> Option<(f64, Option<f64>)> {
    separated_barrier(search, saved_reactants(search)?)
}

/// A 2→2 search's barrier from separated reactants' electronic and Gibbs
/// energies (hartree), ΔE‡ and ΔG‡ in kcal/mol.
pub fn separated_barrier(
    search: &CalcResult,
    (energy, gibbs): (f64, Option<f64>),
) -> Option<(f64, Option<f64>)> {
    let ts = search.energy_hartree?;
    let gibbs = gibbs
        .zip(search.thermo.as_ref())
        .map(|(reactants, thermo)| {
            (ts + thermo.gibbs_correction_hartree - reactants) * KCAL_PER_HARTREE
        });
    Some(((ts - energy) * KCAL_PER_HARTREE, gibbs))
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
        mlip_electronic: crate::calculation_result::MlipElectronicOverride::FollowPreference,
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

/// Identity of an MLIP checkpoint (`model_id` plus its pinned SHA-256 weights
/// digest) so reaction energies and schemes never mix endpoints calculated
/// with different weights that share a model ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MlipIdentity {
    pub model_id: String,
    pub weights_sha256: Option<String>,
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
    mlip: Option<&MlipIdentity>,
) -> bool {
    let qcdata::Settings::Xtb(settings) = &result.settings else {
        return false;
    };
    optimized_at_level(result, frame, species, level, mlip)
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
    mlip: Option<&MlipIdentity>,
) -> bool {
    let qcdata::Settings::Xtb(settings) = &result.settings else {
        return false;
    };
    let optimized = result.task == qcdata::Task::Optimize
        && result.status == qcdata::Status::Converged
        && result.energy_hartree.is_some_and(f64::is_finite);
    let mlip_matches = level.method != qcdata::XtbMethod::Mlip
        || mlip.is_some_and(|expected| {
            settings.mlip.as_ref().is_some_and(|m| {
                m.model_id == expected.model_id
                    && expected.weights_sha256.is_some()
                    && m.weights_sha256 == expected.weights_sha256
            })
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
    mlip: Option<&MlipIdentity>,
) -> bool {
    view.freshness == Freshness::Current
        && view.attachment.atoms.iter().flatten().count() == species.atoms.len()
        && species
            .atoms
            .iter()
            .all(|id| view.attachment.atoms.contains(&Some(*id)))
        && matches_minimum_with_mlip(&view.stored.result, view.frame, species, task, level, mlip)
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
    mlip: Option<&MlipIdentity>,
) -> Option<science::ResultView<'a>> {
    let &atom = species.atoms.first()?;
    science::results_for(doc, atom)
        .into_iter()
        .rev()
        .find(|view| eligible(view, species, task, level, mlip))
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
    mlip: Option<&MlipIdentity>,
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
            eligible(view, &species, CalcTask::OptFreq, level, mlip)
                && view.stored.result.vibrations.as_ref().is_some_and(|v| {
                    v.frequencies_cm1
                        .iter()
                        .all(|frequency| frequency.is_finite() && *frequency >= -20.)
                })
                || !frequencies && eligible(view, &species, CalcTask::Optimize, level, mlip)
                || !frequencies
                    && view.freshness == Freshness::Current
                    && view.attachment.atoms.iter().flatten().count() == species.atoms.len()
                    && species
                        .atoms
                        .iter()
                        .all(|id| view.attachment.atoms.contains(&Some(*id)))
                    && matches!(&view.stored.result.settings, qcdata::Settings::Xtb(settings)
                        if settings.convergence == Some(qcdata::Convergence::Tight))
                    && optimized_at_level(&view.stored.result, view.frame, &species, level, mlip)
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
    mlip: Option<&MlipIdentity>,
) -> Option<science::ResultView<'a>> {
    let index = doc.science.results.len().checked_sub(1)?;
    science::results_for(doc, *species.atoms.first()?)
        .into_iter()
        .find(|view| view.index == index && eligible(view, species, task, level, mlip))
}

/// Weighted products minus reactants, in kcal/mol, at one calculation level.
pub fn totals<'a>(
    values: impl IntoIterator<Item = (&'a Species, &'a CalcResult)>,
    task: CalcTask,
    level: Level,
) -> Option<Totals> {
    let mut energy = 0.;
    let mut gibbs = (task == CalcTask::OptFreq).then_some(0.);
    let mut reactants = (0., gibbs);
    for (species, result) in values {
        if result.status != qcdata::Status::Converged
            || !matches!(&result.settings, qcdata::Settings::Xtb(settings) if level.matches(settings))
        {
            return None;
        }
        let coefficient = f64::from(species.coefficient) * if species.product { 1. } else { -1. };
        let electronic = result.energy_hartree.filter(|e| e.is_finite())?;
        energy += coefficient * electronic;
        if !species.product {
            reactants.0 -= coefficient * electronic;
        }
        if let Some(total) = &mut gibbs {
            let correction = result.thermo.as_ref()?.gibbs_correction_hartree;
            *total += coefficient * (electronic + correction);
            if let Some(reactants) = reactants.1.as_mut().filter(|_| !species.product) {
                *reactants -= coefficient * (electronic + correction);
            }
        }
    }
    let energy = energy * KCAL_PER_HARTREE;
    let gibbs = gibbs.map(|g| g * KCAL_PER_HARTREE);
    (energy.is_finite() && gibbs.is_none_or(f64::is_finite)).then_some(Totals {
        level,
        energy,
        gibbs,
        reactants: Some(reactants),
    })
}

#[cfg(test)]
mod tests;
