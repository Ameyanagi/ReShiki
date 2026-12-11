//! Convert calculation reports and stage their results as document edits.

use crate::calculation_model::{CalculationModel, model_shows};
use crate::document::Document;
use crate::orbital_levels::{self, Column};
use crate::qcdata::{self, CalcResult, Frame, Status, Task, TransitionStateId, XtbMethod};
use crate::science::{self, Attached, Freshness, Launch, ScienceError, Stored};
use crate::transaction;
use crate::xtb_data::{arrow, ts::DiscoveredSegment, xtb68};

mod drawn;
#[cfg(not(target_arch = "wasm32"))]
mod ordinary;
pub use drawn::{attach_drawn_result, same_drawn_atoms};
#[cfg(not(target_arch = "wasm32"))]
pub use ordinary::{ConvertedReport, ReportMetadata, from_report, job, job_for_frame};

/// A calculation task selected by an xTB caller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CalcTask {
    Energy,
    #[default]
    Optimize,
    OptFreq,
    Frequencies,
    /// A conformer search.
    Conformers,
}

impl CalcTask {
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::Energy, "Energy"),
        (Self::Optimize, "Optimize"),
        (Self::OptFreq, "Opt + freq"),
        (Self::Frequencies, "Frequencies"),
        (Self::Conformers, "Conformers"),
    ];

    /// The Task segment's label: "Opt+freq" keeps three on a 260 pt row.
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Energy => "Energy",
            Self::Optimize => "Optimize",
            Self::OptFreq => "Opt+freq",
            Self::Frequencies => "Frequencies",
            Self::Conformers => "Conformers",
        }
    }

    pub fn optimizes(self) -> bool {
        matches!(self, Self::Optimize | Self::OptFreq)
    }

    pub fn frequencies(self) -> bool {
        matches!(self, Self::OptFreq | Self::Frequencies)
    }

    pub fn limit(self) -> usize {
        match self {
            Self::Energy | Self::Optimize => qcdata::MAX_CALC_ATOMS,
            Self::OptFreq | Self::Frequencies => qcdata::MAX_HESSIAN_ATOMS,
            Self::Conformers => reshiki_xtb_jobs::conformers::MAX_ATOMS,
        }
    }
}

/// The electronic temperature "Retry at 1000 K" uses.
pub const RETRY_TEMPERATURE_K: f64 = 1000.;

/// How an MLIP job resolves optional single-point xTB electronic properties.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MlipElectronicOverride {
    /// Follow the user's current preference in Settings / Predict.
    #[default]
    FollowPreference,
    /// Explicitly disable hybrid xTB (pure MLIP only).
    Disabled,
    /// Explicitly run hybrid xTB with this saved method (`GFN2-xTB` or `g-xTB`).
    Method(XtbMethod),
}

/// Settings shared by ordinary xTB launches and report conversion.
#[derive(Clone, PartialEq)]
pub struct JobConfig {
    pub task: CalcTask,
    pub method: XtbMethod,
    pub charge: i32,
    pub unpaired: u32,
    /// One of [`crate::science::SOLVENTS`]; `None` for the gas phase and for GFN-FF.
    pub solvent: Option<&'static str>,
    /// "xtb 6.8 compatible" numerical conventions.
    pub xtb68: bool,
    /// SCF overrides; `None` is the method's default. Always `None` for GFN-FF.
    pub accuracy: Option<f64>,
    pub temperature_k: Option<f64>,
    pub max_iterations: Option<u32>,
    pub threads: u32,
    pub tight: bool,
    /// Drawing atoms the optimizer holds fixed.
    pub fixed: Vec<u64>,
    /// Optional ML potential model ID override (`None` uses the ★ default model).
    pub mlip_model: Option<String>,
    /// Override for computing xTB electronic properties on MLIP geometries.
    pub mlip_electronic: MlipElectronicOverride,
}

impl std::fmt::Debug for JobConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = f.debug_struct("JobConfig");
        s.field("task", &self.task)
            .field("method", &self.method)
            .field("charge", &self.charge)
            .field("unpaired", &self.unpaired)
            .field("solvent", &self.solvent)
            .field("xtb68", &self.xtb68)
            .field("accuracy", &self.accuracy)
            .field("temperature_k", &self.temperature_k)
            .field("max_iterations", &self.max_iterations)
            .field("threads", &self.threads)
            .field("tight", &self.tight)
            .field("fixed", &self.fixed);
        if self.mlip_model.is_some() {
            s.field("mlip_model", &self.mlip_model);
        }
        if self.mlip_electronic != MlipElectronicOverride::FollowPreference {
            s.field("mlip_electronic", &self.mlip_electronic);
        }
        s.finish()
    }
}

impl JobConfig {
    /// The same calculation at the retry electronic temperature, unless it
    /// already runs that hot (or has no SCF).
    pub fn hotter(&self) -> Option<Self> {
        (reshiki_xtb_jobs::method::supports_scf(self.method)
            && self
                .temperature_k
                .is_none_or(|kelvin| kelvin < RETRY_TEMPERATURE_K))
        .then(|| Self {
            temperature_k: Some(RETRY_TEMPERATURE_K),
            ..self.clone()
        })
    }
}

/// The result and launch state a host supplies after finishing a report.
pub struct StoreInput<'a> {
    pub launch: &'a Launch,
    pub frames: &'a [Frame],
    pub result: &'a CalcResult,
    pub generated: Option<&'a CalculationModel>,
    /// Model positions before a push along an imaginary mode, in launch order.
    pub accepted: Option<&'a [[f64; 3]]>,
    pub pushed: bool,
    /// Whether this is still the source document. Desktop callers check the epoch.
    pub same_source: bool,
    pub segments: &'a [DiscoveredSegment],
    /// The host's current endpoint-energy batch arrow, when storing a species result.
    pub energy_arrow: Option<u64>,
    /// Keep the drawing's model and geometry: a species whose model would
    /// replace a 2→2 search's encounter complex keeps its geometry with its
    /// result until the search's own result replaces the complex.
    pub withheld: bool,
}

/// Data for relinking a placed molecular orbital diagram.
pub struct OrbitalRefresh {
    pub columns: Vec<Column>,
    pub alpha_gap: bool,
}

impl OrbitalRefresh {
    /// Relink live MO diagrams that belong to the molecule just calculated.
    pub fn relink(&self, doc: &mut Document, atoms: &[Option<u64>], result_key: &str) {
        for mo in doc.graphics.iter_mut().filter_map(|g| g.mo.as_deref_mut()) {
            if mo.linked && mo.molecule.is_some() && atoms.contains(&mo.molecule) {
                mo.relink(result_key.to_owned(), self.columns.clone());
                mo.alpha_gap = self.alpha_gap;
            }
        }
    }
}

/// The stored result's identity and which updates its launch allowed.
pub struct StoreDetails {
    pub attached: Attached,
    pub result_row: u64,
    pub result_key: String,
    pub transition_state_id: Option<TransitionStateId>,
    /// The current endpoint-energy or TS arrow, before the 3D model check for row placement.
    pub reaction_arrow: Option<u64>,
    pub orbitals: Option<OrbitalRefresh>,
    pub model_moved: bool,
    pub optimizes_geometry: bool,
    pub geometry_applied: bool,
    pub geometry_error: Option<ScienceError>,
    pub unconverged_push: bool,
    pub segment_errors: Vec<ScienceError>,
}

impl StoreDetails {
    pub fn stored<'a>(&self, doc: &'a Document) -> Option<&'a Stored> {
        doc.science
            .results
            .iter()
            .rev()
            .find(|stored| stored.row == self.result_row)
    }
}

/// Whether a staged store can proceed or needs stereo review.
#[derive(Debug)]
pub enum StoreDecision {
    /// The document and geometry allow the store to proceed.
    Proceed,
    /// The caller approved proceeding past a review.
    ProceedForced,
    /// Keep the result without moving the model and explain why.
    ProceedWithNote(&'static str),
    /// Stereo changed, or the check failed. Wait for approval.
    PauseForStereoReview(Result<Vec<science::StereoChange>, ScienceError>),
}

/// The staged drawing, tied to the document it was prepared against.
pub struct PreparedStore<'a> {
    before: &'a Document,
    document: Document,
    details: StoreDetails,
}

impl PreparedStore<'_> {
    pub fn details(&self) -> &StoreDetails {
        &self.details
    }

    /// Decide whether to save a staged result, with the same precedence as the desktop.
    pub fn decision(&self, launch: &Launch, frames: &[Frame], forced: bool) -> StoreDecision {
        if self.details.attached.freshness == Freshness::Stale {
            return StoreDecision::ProceedWithNote(
                "The molecule changed during the calculation: the result is kept, the 3D model is unchanged.",
            );
        }
        if self.details.model_moved {
            return StoreDecision::ProceedWithNote(
                "The 3D model changed during the calculation: the result is kept, the model is not moved.",
            );
        }
        if forced {
            return StoreDecision::ProceedForced;
        }
        let Some(frame) = frames.first().filter(|_| self.details.optimizes_geometry) else {
            return StoreDecision::Proceed;
        };
        match science::stereo_changes(self.before, &launch.atoms, frame) {
            Ok(changes) if changes.is_empty() => StoreDecision::Proceed,
            review => StoreDecision::PauseForStereoReview(review),
        }
    }

    /// Existing linked figures can join the same edit before reconciliation.
    pub fn for_figure_refresh(&mut self) -> (&mut Document, &StoreDetails) {
        (&mut self.document, &self.details)
    }
}

/// The reconciled drawing and the edit token the host can commit to its history.
pub struct CommittedStore {
    pub document: Document,
    pub edit: transaction::Reconciled,
    pub details: StoreDetails,
}

/// Attach local saddles followed by the main result, then stage eligible 3D
/// changes. The source drawing is available for review until the host commits.
pub fn prepare_store<'a>(
    before: &'a Document,
    input: StoreInput<'_>,
) -> Result<PreparedStore<'a>, ScienceError> {
    let mut document = before.clone();
    let launch = input.launch;
    let segment_errors = if input.same_source && !input.segments.is_empty() {
        // Placed elementary-step profiles bind to these records on reopen.
        let atoms: Vec<_> = launch.atoms.iter().flatten().copied().collect();
        input
            .segments
            .iter()
            .filter_map(|segment| {
                attach_drawn_result(
                    &mut document,
                    &atoms,
                    Some(launch),
                    &segment.ts,
                    &segment.frames,
                )
                .err()
            })
            .collect()
    } else {
        Vec::new()
    };
    let attached = science::attach(
        &mut document,
        launch,
        input.frames.to_vec(),
        input.result.clone(),
    )?;
    let current = attached.freshness == Freshness::Current;
    let model_moved = !input.withheld
        && (input
            .generated
            .is_some_and(|model| !input.same_source || !current || !model.apply(&mut document))
            || !model_shows(
                &document,
                &launch.atoms,
                input.accepted.unwrap_or(&launch.frame.positions_angstrom),
            ));

    let optimizes_geometry = matches!(input.result.task, Task::Optimize | Task::Conformers);
    let unconverged_push = input.pushed && !matches!(input.result.status, Status::Converged);
    let geometry =
        (optimizes_geometry && !input.withheld && !unconverged_push && !model_moved && current)
            .then(|| {
                science::apply_geometry(&mut document, attached.attachment, &input.result.frame)
            });
    let geometry_applied = matches!(geometry, Some(Ok(())));
    let reaction_arrow = if input.same_source && current {
        input
            .energy_arrow
            .or_else(|| arrow::placement_arrow(before, input.result))
    } else {
        None
    };

    let stored = document
        .science
        .results
        .last()
        .ok_or(ScienceError::Unknown)?;
    let orbitals = if current
        && !model_moved
        && (!optimizes_geometry || geometry_applied)
        && let Some(orbitals) = &stored.result.orbitals
    {
        let columns = orbital_levels::columns(orbitals);
        (!columns.is_empty()).then(|| OrbitalRefresh {
            columns,
            alpha_gap: xtb68(&stored.result),
        })
    } else {
        None
    };
    let details = StoreDetails {
        attached,
        result_row: stored.row,
        result_key: science::result_key(&stored.result),
        transition_state_id: stored.result.transition_state_id(),
        reaction_arrow,
        orbitals,
        model_moved,
        optimizes_geometry,
        geometry_applied,
        geometry_error: geometry.and_then(Result::err),
        unconverged_push,
        segment_errors,
    };
    Ok(PreparedStore {
        before,
        document,
        details,
    })
}

/// Reconcile the staged edit, including placing a current model in the
/// reaction row. Rejection leaves the source drawing intact.
pub fn commit_store(prepared: PreparedStore<'_>) -> Result<CommittedStore, transaction::Rejection> {
    let PreparedStore {
        before,
        mut document,
        details,
    } = prepared;
    let reaction = details.reaction_arrow.filter(|_| !details.model_moved);
    let edit = transaction::prepare_edit(
        &mut document,
        before.clone(),
        |doc, before| match reaction {
            Some(arrow) => transaction::reconcile_with_reaction_row(doc, before, arrow),
            None => transaction::reconcile(doc, before),
        },
    )?;
    Ok(CommittedStore {
        document,
        edit,
        details,
    })
}

#[cfg(test)]
pub(crate) mod tests;
