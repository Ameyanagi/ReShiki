//! Select the starting model and prepare, generate and stage its replacement.
use super::{CalculationModel, element_name, model_note};
use crate::{
    document::Document,
    geometry::{
        self, AtomProblem, Client, ForceField, ModelGeneration, Optimized, Prepared, Radical,
    },
    models3d::{Display, Model3d},
    science::{self, Launch, ScienceError},
};

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
use super::refine::{self, Refinement, Rough};

pub enum Decision {
    Ready(Launch),
    Cluster(Box<CalculationModel>),
    Generate(ModelGeneration),
    /// The linked model cannot be regenerated (for example, imported file geometry).
    Unavailable(ScienceError),
}

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error(transparent)]
    Science(#[from] ScienceError),
    #[error("Can't build a starting 3D structure: {0}")]
    Cluster(#[from] geometry::Error),
}

/// A reaction species inside a 2→2 search's encounter complex never runs in
/// it, which stays in the drawing until the search's result: it gets a model
/// of its own, from its metal cluster or generated.
pub fn species_in_complex(doc: &Document, atoms: &[u64]) -> Result<Decision, LaunchError> {
    Ok(match geometry::metal_cluster_start(doc, atoms)? {
        Some(mut model) => {
            model.display = Display::Both;
            Decision::Cluster(Box::new(CalculationModel::new(doc, model, None)))
        }
        None => Decision::Generate(Default::default()),
    })
}

/// A user calculation takes the whole model, a reaction or search takes one molecule.
/// Only the first attempt may start a generation.
pub fn decide(
    doc: &Document,
    atoms: &[u64],
    charge: i32,
    unpaired: u32,
    whole_model: bool,
    staged: Option<&CalculationModel>,
    generation_started: bool,
) -> Result<Decision, LaunchError> {
    let atom = *atoms.first().ok_or(ScienceError::Gone)?;
    let launch = if whole_model {
        science::launch_model
    } else {
        science::launch
    };
    let launch = |doc: &Document| launch(doc, atom, charge, unpaired.saturating_add(1));
    let result = if let Some(model) = staged {
        let mut doc = doc.clone();
        if model.apply(&mut doc) {
            launch(&doc)
        } else {
            Err(ScienceError::StaleModel)
        }
    } else {
        launch(doc)
    };
    match result {
        Ok(launch) => Ok(Decision::Ready(launch)),
        Err(reason @ (ScienceError::NoModel | ScienceError::StaleModel))
            if !generation_started && staged.is_none() =>
        {
            let cluster = geometry::coordination_start(doc, atoms)?;
            let generation = ModelGeneration::for_calculation(doc, atoms);
            if let Some(mut model) = cluster {
                model.display = Display::Both;
                let target = generation.and_then(|generation| generation.target);
                return Ok(Decision::Cluster(Box::new(CalculationModel::new(
                    doc, model, target,
                ))));
            }
            Ok(match generation {
                Some(settings) => Decision::Generate(settings),
                None => Decision::Unavailable(reason),
            })
        }
        Err(error) => Err(error.into()),
    }
}

/// The atoms and display for an Update come from the linked model.
/// A target that no longer exists has no source.
pub fn source(
    doc: &Document,
    atoms: Vec<u64>,
    display: Display,
    generation: ModelGeneration,
) -> Result<Option<(Vec<u64>, Display)>, &'static str> {
    let Some(index) = generation.target else {
        return Ok(Some((atoms, display)));
    };
    let Some(model) = doc.models.get(index) else {
        return Ok(None);
    };
    let atoms = model.chemistry_ids(doc);
    if atoms
        .first()
        .is_some_and(|id| crate::molecule_names::component(doc, *id).len() != atoms.len())
        || doc.models.iter().any(|other| {
            other.linked_atoms.iter().any(|id| atoms.contains(id))
                && other.linked_atoms.iter().any(|id| !atoms.contains(id))
        })
    {
        return Err("No 3D model: the source must be one connected structure");
    }
    if doc
        .models
        .iter()
        .any(|model| model.is_file_derived() && atoms.iter().any(|id| model.contains(*id)))
    {
        return Err("No 3D model: the structure has geometry from a file");
    }
    Ok(Some((atoms, model.display)))
}

/// Default calculation method used when generating a 3D model ("Show as 3D" / "Show as 2D and 3D").
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Model3dMethod {
    /// MMFF94s for ordinary organic molecules; automatically falls back to UFF and MLIP/xTB refinement when needed.
    #[default]
    Auto,
    /// Use UFF directly unless the structure requires further refinement.
    Uff,
    /// Refine the 3D start with GFN-FF.
    GfnFf,
    /// Refine the 3D start with GFN2-xTB (uses g-xTB for lanthanides/actinides > Rn).
    Gfn2Xtb,
    /// Refine the 3D start with g-xTB.
    GXtb,
    /// Refine the 3D start with the default ★ ML potential (falls back to GFN2-xTB / g-xTB when unavailable or incompatible).
    Mlip,
}

impl Model3dMethod {
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub const ALL: [Self; 6] = [
        Self::Auto,
        Self::Uff,
        Self::GfnFf,
        Self::Gfn2Xtb,
        Self::GXtb,
        Self::Mlip,
    ];
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
    pub const ALL: [Self; 2] = [Self::Auto, Self::Uff];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Uff => "UFF",
            Self::GfnFf => "GFN-FF",
            Self::Gfn2Xtb => "GFN2-xTB",
            Self::GXtb => "g-xTB",
            Self::Mlip => "MLIP",
        }
    }
}

pub struct Build {
    pub method: Model3dMethod,
    pub target: Option<usize>,
    pub force_field: ForceField,
    pub seed: i32,
    pub prepared: Prepared,
    /// Keep the strict refusal when relaxed preparation succeeds.
    strict_error: Option<geometry::Error>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub rough: Option<Rough>,
}

pub enum Generated {
    Model(Model3d),
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    Refine(Option<Refinement>),
}

impl Build {
    pub fn prepare(
        doc: &Document,
        atoms: &[u64],
        settings: ModelGeneration,
    ) -> Result<Self, Failure> {
        Self::prepare_with_method(doc, atoms, settings, Model3dMethod::Auto)
    }

    pub fn prepare_with_method(
        doc: &Document,
        atoms: &[u64],
        settings: ModelGeneration,
        method: Model3dMethod,
    ) -> Result<Self, Failure> {
        let (prepared, strict_error) = match Prepared::starting(doc, atoms, geometry::Mode::Strict)
        {
            Ok(prepared) => (prepared, None),
            Err(strict) => (
                Prepared::starting(doc, atoms, geometry::Mode::Relaxed).map_err(build_failure)?,
                Some(strict),
            ),
        };
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        let mut rough = None;
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        let prepared = refine::prepare(prepared, &mut rough).map_err(build_failure)?;
        #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
        prepared.check_generation().map_err(build_failure)?;
        Ok(Self {
            prepared: prepared.without_retained_depth(),
            target: settings.target,
            method,
            force_field: if method == Model3dMethod::Uff {
                ForceField::Uff
            } else {
                settings.force_field
            },
            seed: settings.seed,
            strict_error,
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            rough,
        })
    }

    pub fn relaxed(&self) -> bool {
        self.strict_error.is_some()
    }

    pub async fn generate(&self, client: &Client) -> Result<Optimized, geometry::Error> {
        client
            .generate_seeded(&self.prepared, self.force_field, self.seed)
            .await
    }

    pub fn generated(&self, _doc: &Document, optimized: &Optimized) -> Result<Generated, Failure> {
        let mut model = self.prepared.model(optimized).map_err(build_failure)?;
        // Keep solver approximations with the displayed model. The field switch
        // and rough start already have their own summary in the build notes.
        model.notes = optimized
            .approximations
            .iter()
            .filter(|note| {
                !note.starts_with("UFF used:")
                    && !note.starts_with("Rough start for an xTB refinement:")
            })
            .take(16)
            .map(|note| model_note(note))
            .collect();
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if refine::needed(self, optimized.force_field) {
            return Ok(Generated::Refine(Refinement::new(
                _doc,
                &self.prepared,
                model,
                optimized,
            )));
        }
        Ok(Generated::Model(model))
    }

    /// Preserve the seed and bounded construction notes on the model itself.
    pub fn finish(&self, model: &mut Model3d, field: ForceField, refinement: Option<String>) {
        model.seed = self.seed;
        let radical = radical_subject(self.prepared.radicals())
            .map(|who| format!("{who}: start built from {UNNAMED_PARENT}, added H removed"));
        model.notes = self
            .caution(field)
            .into_iter()
            .chain(refinement)
            .chain(radical)
            .map(|note| model_note(&note))
            .chain(std::mem::take(&mut model.notes))
            .take(16)
            .collect();
    }

    pub fn stage(&self, doc: &Document, model: Model3d) -> CalculationModel {
        CalculationModel::new(doc, model, self.target)
    }

    fn caution(&self, field: ForceField) -> Option<String> {
        match &self.strict_error {
            Some(geometry::Error::Atom {
                symbol,
                problem: AtomProblem::NoMmffParameters,
                ..
            }) => Some(format!(
                "Approximate {field} model · MMFF has no parameters for {symbol} ({})",
                element_name(symbol)
            )),
            Some(_) => Some(format!("Approximate {field} model · relaxed checks")),
            None if field != self.force_field => Some(format!(
                "{field} used: no {} parameters for this molecule",
                self.force_field
            )),
            None => None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct Failure {
    pub message: String,
    pub atom: Option<u64>,
}

impl Failure {
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub fn no_atoms_to_refine() -> Self {
        Self::other("No atoms to refine")
    }

    pub fn other(error: impl std::fmt::Display) -> Self {
        Self {
            message: format!("Can't build a starting 3D structure: {error}"),
            atom: None,
        }
    }
}

fn build_failure(error: geometry::Error) -> Failure {
    let geometry::Error::Atom {
        atom,
        symbol,
        problem,
        ..
    } = &error
    else {
        return Failure::other(error);
    };
    let name = element_name(symbol);
    let sentence = match problem {
        AtomProblem::NoMmffParameters | AtomProblem::NoParameters => {
            "The force field has no parameters for it".into()
        }
        AtomProblem::WrongShape { bonds } => {
            let noun = if *bonds == 1 { "bond" } else { "bonds" };
            format!("The force field gives {name} with {bonds} {noun} the wrong shape")
        }
        AtomProblem::Query => "It is a query atom; give it an element".into(),
        AtomProblem::OutOfRange => "Its charge, isotope or hydrogen count is out of range".into(),
    };
    Failure {
        message: format!("Can't build a starting 3D structure for {symbol} ({name}). {sentence}."),
        atom: Some(*atom),
    }
}

/// Replaced by the parent's IUPAC name once naming answers.
pub const UNNAMED_PARENT: &str = "its closed-shell parent";

pub fn radical_subject(radicals: &[Radical]) -> Option<String> {
    match radicals {
        [] => None,
        [radical] if radical.electrons == 1 => Some(format!("{} is a radical", radical.label)),
        // Two electrons on one atom may be a singlet or a triplet.
        [radical] => Some(format!(
            "{} has {} nonbonding electrons",
            radical.label, radical.electrons
        )),
        _ => {
            let labels: Vec<_> = radicals
                .iter()
                .map(|radical| radical.label.as_str())
                .collect();
            Some(format!("{} are radical centers", labels.join(", ")))
        }
    }
}

/// Notes carried by the model whose geometry was launched.
#[cfg(not(target_arch = "wasm32"))]
pub fn build_notes<'a>(
    doc: &'a Document,
    launch: &Launch,
    staged: Option<&'a CalculationModel>,
) -> &'a [String] {
    if let Some(model) = staged {
        return model.notes();
    }
    launch
        .atoms
        .iter()
        .flatten()
        .next()
        .and_then(|first| doc.models.iter().find(|model| model.contains(*first)))
        .map_or(&[], |model| model.notes.as_slice())
}
