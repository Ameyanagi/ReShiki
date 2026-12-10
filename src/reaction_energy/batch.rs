//! Sequence independent endpoint calculations against a single reaction.

use super::{
    EndpointResult, hydrogen_launch, job_config, matches_minimum_with_mlip, newly_stored_with_mlip,
    reusable_with_mlip, totals, valid_species,
};
use crate::calculation_result::{CalcTask, JobConfig};
use crate::document::Document;
use crate::qcdata::{CalcResult, Frame};
use crate::science::{self, Freshness, Launch, Stored};
use crate::xtb_data::{Level, species::Species};
use std::sync::{Arc, Weak};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartError {
    InvalidTerms,
    MissingReaction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    ReactionChanged,
    StaleResult,
    SpeciesNotConverged,
    HydrogenNotConverged,
}

impl std::fmt::Display for StopReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::ReactionChanged => "Reaction energy stopped: the reaction changed",
            Self::StaleResult => "Reaction energy stopped: a species result is stale",
            Self::SpeciesNotConverged => {
                "Reaction energy stopped: the species optimization did not converge"
            }
            Self::HydrogenNotConverged => {
                "Reaction energy stopped: the H₂ optimization did not converge"
            }
        })
    }
}

pub enum Step {
    /// The batch has already accepted the stored minimum as an input.
    Reused,
    /// Run an ordinary optimization. Only calculation-only H₂ supplies a launch.
    Run {
        atoms: Vec<u64>,
        config: JobConfig,
        launch: Option<Launch>,
    },
    Complete(EndpointResult),
}

/// Independent endpoint optimizations in reviewed species order.
pub struct Batch {
    arrow: u64,
    species: Vec<Species>,
    task: CalcTask,
    level: Level,
    mlip_model: Option<String>,
    snapshot: String,
    inputs: Vec<Input>,
    reused: usize,
}

impl Batch {
    pub fn new(
        doc: &Document,
        arrow: u64,
        species: Vec<Species>,
        task: CalcTask,
        level: Level,
    ) -> Result<Self, StartError> {
        if !task.optimizes() || !valid_species(doc, &species) {
            return Err(StartError::InvalidTerms);
        }
        let snapshot = snapshot(doc, arrow, &species).ok_or(StartError::MissingReaction)?;
        Ok(Self {
            arrow,
            species,
            task,
            level: level.effective(),
            mlip_model: None,
            snapshot,
            inputs: Vec::new(),
            reused: 0,
        })
    }

    pub fn with_mlip_model(mut self, mlip_model: Option<String>) -> Self {
        self.mlip_model = mlip_model;
        self
    }

    pub fn arrow(&self) -> u64 {
        self.arrow
    }

    pub fn species(&self) -> &[Species] {
        &self.species
    }

    pub fn level(&self) -> Level {
        self.level
    }

    pub fn task(&self) -> CalcTask {
        self.task
    }

    pub fn inputs(&self) -> &[Input] {
        &self.inputs
    }

    pub fn reused(&self) -> usize {
        self.reused
    }

    /// Each reactant's optimized geometry, with the drawing atom of each
    /// frame atom.
    pub fn reactant_frames(&self, doc: &Document) -> Option<Vec<super::ReactantFrame>> {
        self.species
            .iter()
            .zip(&self.inputs)
            .filter(|(species, _)| !species.product)
            .map(|(_, input)| {
                let atoms = doc.science.attachment(input.attachment()?)?.atoms.clone();
                Some((Arc::clone(input.frame(doc)?), atoms))
            })
            .collect()
    }

    pub fn is_current(&self, doc: &Document) -> bool {
        snapshot(doc, self.arrow, &self.species).as_ref() == Some(&self.snapshot)
    }

    /// After Run, accept its result before asking for the next term.
    pub fn step(&mut self, doc: &Document, threads: u32) -> Result<Step, StopReason> {
        self.require_current(doc)?;
        let Some(species) = self.species.get(self.inputs.len()) else {
            return self
                .result_with(doc, self.inputs.iter())
                .map(Step::Complete)
                .ok_or(StopReason::StaleResult);
        };
        if let Some(view) = reusable_with_mlip(
            doc,
            species,
            self.task,
            self.level,
            self.mlip_model.as_deref(),
        ) {
            self.inputs.push(Input::from_view(view));
            self.reused += 1;
            return Ok(Step::Reused);
        }
        let mut config = job_config(species, self.task, self.level, threads);
        config.mlip_model = self.mlip_model.clone();
        Ok(Step::Run {
            atoms: species.atoms.clone(),
            config,
            launch: species.atoms.is_empty().then(hydrogen_launch),
        })
    }

    /// Accept a drawn species just committed by ordinary result storage.
    pub fn accept_stored(&mut self, doc: &Document) -> Result<(), StopReason> {
        self.require_current(doc)?;
        let view = self
            .species
            .get(self.inputs.len())
            .and_then(|species| {
                newly_stored_with_mlip(
                    doc,
                    species,
                    self.task,
                    self.level,
                    self.mlip_model.as_deref(),
                )
            })
            .ok_or(StopReason::SpeciesNotConverged)?;
        self.inputs.push(Input::from_view(view));
        Ok(())
    }

    /// Accept calculation-only H₂ without attaching it to the drawing.
    pub fn accept_hydrogen(
        &mut self,
        doc: &Document,
        result: CalcResult,
        frame: Option<Frame>,
    ) -> Result<(), StopReason> {
        self.require_current(doc)?;
        let frame = frame
            .filter(|frame| {
                self.species.get(self.inputs.len()).is_some_and(|species| {
                    species.atoms.is_empty()
                        && matches_minimum_with_mlip(
                            &result,
                            frame,
                            species,
                            self.task,
                            self.level,
                            self.mlip_model.as_deref(),
                        )
                })
            })
            .ok_or(StopReason::HydrogenNotConverged)?;
        self.inputs.push(Input {
            attachment: None,
            result: Arc::new(result),
            previous: Vec::new(),
            calculation_frame: Some(Arc::new(frame)),
        });
        Ok(())
    }

    /// Preview completion on a staged document before committing its latest
    /// result. Remaining terms must already have eligible stored minima.
    pub fn finishing_result(&self, doc: &Document) -> Option<EndpointResult> {
        if !self.is_current(doc) {
            return None;
        }
        let (current, remaining) = self.species.get(self.inputs.len()..)?.split_first()?;
        let mut tail = vec![Input::from_view(newly_stored_with_mlip(
            doc,
            current,
            self.task,
            self.level,
            self.mlip_model.as_deref(),
        )?)];
        for species in remaining {
            tail.push(Input::from_view(reusable_with_mlip(
                doc,
                species,
                self.task,
                self.level,
                self.mlip_model.as_deref(),
            )?));
        }
        self.result_with(doc, self.inputs.iter().chain(&tail))
    }

    /// Read a completed batch while its chemistry and exact inputs are current.
    pub fn result(&self, doc: &Document) -> Option<EndpointResult> {
        if self.inputs.len() != self.species.len() || !self.is_current(doc) {
            return None;
        }
        self.result_with(doc, self.inputs.iter())
    }

    /// Follow light or pinned copies while keeping Undo's original identity.
    pub fn follow_result(&mut self, old: &Stored, new: &Stored) {
        for input in &mut self.inputs {
            if input.attachment == Some(old.attachment) && input.matches(&old.result) {
                input
                    .previous
                    .retain(|previous| previous.strong_count() > 0);
                input.previous.push(Arc::downgrade(&input.result));
                input.result = Arc::clone(&new.result);
            }
        }
    }

    fn require_current(&self, doc: &Document) -> Result<(), StopReason> {
        self.is_current(doc)
            .then_some(())
            .ok_or(StopReason::ReactionChanged)
    }

    fn result_with<'a>(
        &self,
        doc: &'a Document,
        inputs: impl Iterator<Item = &'a Input> + Clone,
    ) -> Option<EndpointResult> {
        let terms = self.species.iter().zip(inputs);
        let totals = totals(
            terms
                .clone()
                .map(|(species, input)| (species, input.result.as_ref())),
            self.task,
            self.level,
        )?;
        EndpointResult::with_frames(
            totals,
            terms.map(|(species, input)| (species, input.current_frame(doc))),
        )
    }
}

/// The exact stored calculation used for a term, including an unattached H₂ result.
pub struct Input {
    attachment: Option<u64>,
    result: Arc<CalcResult>,
    previous: Vec<Weak<CalcResult>>,
    calculation_frame: Option<Arc<Frame>>,
}

impl Input {
    fn from_view(view: science::ResultView<'_>) -> Self {
        Self {
            attachment: Some(view.stored.attachment),
            result: Arc::clone(&view.stored.result),
            previous: Vec::new(),
            calculation_frame: None,
        }
    }

    pub fn attachment(&self) -> Option<u64> {
        self.attachment
    }

    pub fn result(&self) -> &Arc<CalcResult> {
        &self.result
    }

    pub fn matches(&self, result: &Arc<CalcResult>) -> bool {
        Arc::ptr_eq(&self.result, result)
            || self.previous.iter().any(|previous| {
                previous
                    .upgrade()
                    .is_some_and(|earlier| Arc::ptr_eq(&earlier, result))
            })
    }

    fn current_frame<'a>(&'a self, doc: &'a Document) -> Option<&'a Arc<Frame>> {
        if let Some(id) = self.attachment
            && (doc.science.attachment(id)?.freshness(doc) != Freshness::Current
                || !doc
                    .science
                    .results
                    .iter()
                    .any(|stored| stored.attachment == id && self.matches(&stored.result)))
        {
            return None;
        }
        self.frame(doc)
    }

    pub fn frame<'a>(&'a self, doc: &'a Document) -> Option<&'a Arc<Frame>> {
        self.calculation_frame
            .as_ref()
            .or_else(|| doc.science.frame(&self.result.frame))
    }
}

/// A conservative snapshot of roles and chemistry, independent of generated
/// 3D models and stored results. Edits never silently carry reviewed settings
/// over to a different species while the queue runs.
fn snapshot(doc: &Document, arrow: u64, species: &[Species]) -> Option<String> {
    if !crate::xtb_data::arrow::is_reaction_arrow(doc, arrow) {
        return None;
    }
    let reaction = doc.reactions.iter().find(|r| r.arrow == arrow)?;
    let mut ids: Vec<_> = species
        .iter()
        .flat_map(|s| s.atoms.iter().copied())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let atoms: Option<Vec<_>> = ids
        .iter()
        .map(|&id| {
            let a = doc.atom(id)?;
            Some(serde_json::json!([
                a.id,
                a.element,
                a.charge,
                a.radical_electrons,
                a.singlet,
                a.isotope,
                a.explicit_h,
                a.no_implicit,
                a.aromatic,
                a.stereo,
                a.stereo_group,
                a.map_num,
                a.purpose,
                a.centroid,
                a.attachment,
            ]))
        })
        .collect();
    let bonds: Vec<_> = doc
        .bonds
        .iter()
        .filter(|b| ids.binary_search(&b.a).is_ok() || ids.binary_search(&b.b).is_ok())
        .map(|b| {
            serde_json::json!([
                b.a,
                b.b,
                b.order,
                b.stereo,
                b.stereo_atoms,
                b.stereo_authoritative,
                b.display,
                b.distance_derived,
            ])
        })
        .collect();
    let chemistry: Vec<_> = species
        .iter()
        .map(|species| science::baseline(doc, &species.atoms))
        .collect();
    let conditions = species
        .iter()
        .any(|s| s.atoms.is_empty())
        .then(|| crate::reactions::calculation_condition_text(doc, reaction).collect::<Vec<_>>());
    Some(
        serde_json::json!([
            reaction.reactants,
            reaction.products,
            atoms?,
            bonds,
            chemistry,
            conditions
        ])
        .to_string(),
    )
}
