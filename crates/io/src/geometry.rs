//! Detached molecular geometry, stable drawing identities and isolated solving.
//! The editor's graph is never reconstructed from the native force field.
mod client;
mod coordination_seed;
mod metal_cluster;
mod view;
mod wire;
pub mod worker;
pub use crate::chemistry::stereo::Point3;
use crate::{
    chemistry::document::{self as molecular, Molecule},
    document::{AtomStereo, Document},
};
pub use client::{Client, Limits};
pub use coordination_seed::{starting_model as coordination_start, vsepr_start};
pub use metal_cluster::starting_model as metal_cluster_start;
pub use reshiki_geometry::{Ensemble, UffCoordination};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
pub use view::{Rotation, ViewFrame};

/// Reproducible conformer sampling for ordinary generation. Regeneration may
/// supply a different nonnegative seed through [`Client::generate_seeded`].
pub const DEFAULT_SEED: i32 = 0x52534b;
/// Ordinary generation needs room for ETKDG to add eight per-conformer
/// offsets to the base seed.
pub const GENERATION_SEED_MAX: i32 = i32::MAX - 8;
/// Maximum number of embeddings requested across one conformer search.
pub const MAX_CONFORMER_STARTS: u32 = 300;
// Let MMFF94s finish flexible starts: ritonavir went from 99/100 at 1000 iterations to 100/100 at 2000.
const ENSEMBLE_ITERATION_LIMIT: u32 = 2000;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Selection(&'static str),
    #[error("3D geometry does not support {0}")]
    Unsupported(&'static str),
    /// A known admission failure tied to a stable drawing atom. The label is
    /// its element symbol followed by its one-based selected-molecule index.
    #[error("Can't build a starting 3D structure for {label}: {problem}")]
    Atom {
        atom: u64,
        symbol: String,
        label: String,
        problem: AtomProblem,
    },
    #[error(
        "3D geometry supports at most {limit} {kind} for this machine budget (requested {count}); larger structures remain editable"
    )]
    Capacity {
        kind: &'static str,
        count: usize,
        limit: usize,
    },
    #[error("Invalid 3D coordinates: {0}")]
    Coordinates(&'static str),
    #[error("3D geometry: {0}")]
    Invalid(String),
    #[error(transparent)]
    Chemistry(#[from] molecular::Error),
    #[error("3D worker I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("3D worker protocol: {0}")]
    Protocol(String),
    #[error("3D worker {0} exceeds its byte limit")]
    Limit(&'static str),
    #[error("3D operation exceeded its time limit")]
    Timeout,
    #[error("3D worker exited with code {code:?}: {diagnostic}")]
    Exit {
        code: Option<i32>,
        diagnostic: String,
    },
}

/// Atom-specific reasons a starting geometry cannot be prepared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AtomProblem {
    #[error("MMFF has no parameters for it")]
    NoMmffParameters,
    #[error("the force field has no parameters for it")]
    NoParameters,
    #[error(
        "the force field gives it the wrong shape with {bonds} bond{}",
        if *bonds == 1 { "" } else { "s" }
    )]
    WrongShape { bonds: usize },
    #[error("it is a wildcard or query atom")]
    Query,
    #[error("its charge, isotope or hydrogen count is out of range")]
    OutOfRange,
}

fn atom_error(atom: u64, symbol: &str, index: usize, problem: AtomProblem) -> Error {
    Error::Atom {
        atom,
        symbol: symbol.into(),
        label: format!("{symbol}{}", index + 1),
        problem,
    }
}

/// Chemistry admission policy. Strict retains the ordinary molecular checks;
/// Relaxed is an explicit approximation for drawing geometry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Strict,
    Relaxed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ForceField {
    Mmff94,
    #[default]
    Mmff94s,
    Uff,
}
pub type Field = ForceField;
impl ForceField {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mmff94 => "MMFF94",
            Self::Mmff94s => "MMFF94s",
            Self::Uff => "UFF",
        }
    }
    fn native(self) -> reshiki_geometry::ForceField {
        match self {
            Self::Mmff94 => reshiki_geometry::ForceField::MMFF94,
            Self::Mmff94s => reshiki_geometry::ForceField::MMFF94s,
            Self::Uff => reshiki_geometry::ForceField::UFF,
        }
    }
    fn from_native(field: reshiki_geometry::ForceField) -> Self {
        match field {
            reshiki_geometry::ForceField::MMFF94 => Self::Mmff94,
            reshiki_geometry::ForceField::MMFF94s => Self::Mmff94s,
            reshiki_geometry::ForceField::UFF => Self::Uff,
        }
    }
}
impl From<ForceField> for crate::models3d::ForceField {
    fn from(field: ForceField) -> Self {
        match field {
            ForceField::Mmff94 => Self::Mmff94,
            ForceField::Mmff94s => Self::Mmff94s,
            ForceField::Uff => Self::Uff,
        }
    }
}
impl std::fmt::Display for ForceField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Whether a calculation needs a new model or an Update, and the parameters
/// that preserve the saved model's reproducible generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelGeneration {
    /// The saved model to replace, or `None` for a molecule without one.
    pub target: Option<usize>,
    pub force_field: ForceField,
    pub seed: i32,
}

impl Default for ModelGeneration {
    fn default() -> Self {
        Self {
            target: None,
            force_field: ForceField::Mmff94s,
            seed: DEFAULT_SEED,
        }
    }
}

impl ModelGeneration {
    /// Use a current saved model as is; otherwise generate a new model or
    /// Update the model linked to the molecule's first atom.
    pub fn for_calculation(source: &Document, atoms: &[u64]) -> Option<Self> {
        let first = atoms.first();
        match source
            .models
            .iter()
            .position(|model| first.is_some_and(|id| model.linked_atoms.contains(id)))
        {
            Some(index) => Self::for_model(source, index, false),
            None => Some(Self::default()),
        }
    }

    /// Update stale generated geometry with its saved settings. A requested
    /// fresh regeneration also works for a current model and advances its
    /// seed, while imported geometry keeps its file-derived lifecycle.
    pub fn for_model(source: &Document, index: usize, fresh: bool) -> Option<Self> {
        let model = source.models.get(index)?;
        if model.is_file_derived() || !fresh && !model.is_stale(source) {
            return None;
        }
        let force_field = match model.force_field {
            crate::models3d::ForceField::Mmff94 => ForceField::Mmff94,
            crate::models3d::ForceField::Mmff94s => ForceField::Mmff94s,
            crate::models3d::ForceField::Uff => ForceField::Uff,
        };
        let seed = if model.seed == 0 {
            DEFAULT_SEED
        } else {
            model.seed
        };
        // ETKDG samples consecutive seeds; a wide stride avoids overlapping batches.
        let seed = if fresh {
            ((i64::from(seed) + 1_000_003) % i64::from(GENERATION_SEED_MAX)) as i32
        } else {
            seed
        };
        Some(Self {
            target: Some(index),
            force_field,
            seed,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Conformer {
    /// Physical angstrom XYZ. Original drawing atoms precede temporary H atoms.
    pub positions: Vec<Point3>,
    pub original_atom_count: usize,
    /// One original atom parent for each appended temporary hydrogen.
    pub hydrogen_parents: Vec<usize>,
}
impl Conformer {
    pub fn validate(&self, originals: usize) -> Result<(), Error> {
        if self.original_atom_count != originals
            || self.positions.len() < originals
            || self.positions.len() > reshiki_geometry::MAX_COORDINATES
            || self.hydrogen_parents.len() != self.positions.len() - originals
            || self.hydrogen_parents.iter().any(|&i| i >= originals)
            || self.positions.iter().any(|p| !valid_point(*p))
        {
            return Err(Error::Coordinates(
                "Conformer dimensions, hydrogen mapping or numeric values changed",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Pin {
    pub atom: usize,
    pub position: Point3,
}

#[derive(Clone, Debug)]
pub struct EnsembleConformer {
    pub conformer: Conformer,
    pub energy: f64,
    pub converged: bool,
}

#[derive(Clone, Debug)]
pub struct Optimized {
    pub conformer: Conformer,
    pub ensemble: Vec<EnsembleConformer>,
    pub initial_energy: f64,
    pub energy: f64,
    pub gradient: Option<Vec<Point3>>,
    pub converged: bool,
    pub iterations: u32,
    pub force_field: ForceField,
    pub diagnostics: Vec<String>,
    /// Approximations actually used by the native force-field calculation.
    pub approximations: Vec<String>,
}

/// A drawn radical centre that [`Prepared::starting`] capped with one
/// hydrogen per radical electron, on the detached force-field input only.
#[derive(Clone, Debug)]
pub struct Radical {
    pub atom: u64,
    /// Element and 1-based position in the molecule, such as "C1".
    pub label: String,
    pub electrons: u8,
}

#[derive(Clone, Debug)]
pub struct Starts {
    pub conformers: Vec<EnsembleConformer>,
    /// The field the worker minimized with: the requested one, or UFF when
    /// the requested field has no parameters for this molecule.
    pub field: ForceField,
    /// Completed worker batches.
    pub batches: u32,
    /// Why sampling stopped before every requested batch ran: the deadline or a
    /// later batch's error, with earlier batches kept. `None` when all ran;
    /// completed sampling can still yield fewer valid conformers than requested.
    pub stopped: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct StereoPinning {
    pub pinned: Vec<u64>,
    pub unpinned: Vec<u64>,
}

#[derive(Clone, Debug)]
pub struct Prepared {
    source: Document,
    materialized: Document,
    molecule: Molecule,
    ids: Vec<u64>,
    drawing_positions: Vec<Point3>,
    units: f64,
    mode: Mode,
    rough: bool,
    skipped_checks: Vec<String>,
    has_metal: bool,
    /// Preview-local overrides keyed by drawing atom ID.
    uff_coordination: HashMap<u64, UffCoordination>,
    radicals: Vec<Radical>,
}
impl Prepared {
    /// Select one full molecular component. An empty selection is accepted only
    /// when the drawing contains exactly one chemical component.
    pub fn new(source: &Document, selection: &[u64]) -> Result<Self, Error> {
        Self::with_limits(source, selection, Limits::default())
    }

    /// Prepare the same complete component while allowing approximate chemistry.
    /// Structural, identity and machine-budget checks remain mandatory.
    pub fn relaxed(source: &Document, selection: &[u64]) -> Result<Self, Error> {
        Self::with_mode(source, selection, Limits::default(), Mode::Relaxed, false)
    }

    /// A rough start for an xTB refinement; see [`reshiki_geometry::Request::rough`].
    pub fn rough(mut self) -> Self {
        self.rough = true;
        self
    }

    /// Explicit budgets support reproducible checks and advanced callers.
    pub fn with_limits(
        source: &Document,
        selection: &[u64],
        limits: Limits,
    ) -> Result<Self, Error> {
        Self::with_mode(source, selection, limits, Mode::Strict, false)
    }

    /// Prepare a new starting geometry. Each drawn radical centre gets the
    /// hydrogens of its closed-shell parent (propane for a propyl radical),
    /// so ordinary chemistry and MMFF accept it; [`Self::model`] leaves those
    /// hydrogens out again. Existing coordinates are relaxed or evaluated
    /// with [`Self::new`] or [`Self::relaxed`], which keep radicals as drawn.
    pub fn starting(source: &Document, selection: &[u64], mode: Mode) -> Result<Self, Error> {
        Self::with_mode(source, selection, Limits::default(), mode, true)
    }

    fn with_mode(
        source: &Document,
        selection: &[u64],
        limits: Limits,
        mode: Mode,
        closed_shell: bool,
    ) -> Result<Self, Error> {
        limits.validate()?;
        let capacity = limits.capacity();
        source.validate().map_err(Error::Invalid)?;
        let selected = component(source, selection)?;
        if selected.len() > capacity.atoms {
            return Err(Error::Capacity {
                kind: "original atoms",
                count: selected.len(),
                limit: capacity.atoms,
            });
        }
        if source
            .atoms
            .iter()
            .any(|a| !a.centroid.is_empty() && a.centroid.iter().any(|id| selected.contains(id)))
        {
            return Err(Error::Unsupported(
                "ring-centre or multi-centre attachment drawings",
            ));
        }
        let generic = &source.generic;
        if generic.links.iter().any(|l| selected.contains(&l.atom))
            || generic
                .repeats
                .iter()
                .any(|u| u.members.iter().any(|id| selected.contains(id)))
        {
            return Err(Error::Unsupported("link nodes or repeating units"));
        }
        let mut part = source.clone();
        part.atoms.retain(|a| selected.contains(&a.id));
        part.bonds
            .retain(|b| selected.contains(&b.a) && selected.contains(&b.b));
        // Only the molecule's own chemistry is kept. Whatever links to what is
        // left out goes with it, such as its name caption (#409).
        part.annotations.clear();
        part.molecule_names.clear();
        part.property_captions.clear();
        part.arrows.clear();
        part.arrow_labels.clear();
        part.graphics.clear();
        part.groups.clear();
        part.reactions.clear();
        part.ring_fills.clear();
        part.depth_appearance.clear();
        part.generic = Default::default();
        part.models.clear();
        part.abbreviations
            .retain(|a| a.members.iter().all(|id| selected.contains(id)));
        for (index, atom) in part.atoms.iter().enumerate() {
            if atom.stereo_group.is_some() {
                return Err(Error::Unsupported("enhanced stereo groups"));
            }
            if !atom.centroid.is_empty() || atom.attachment.is_some() {
                return Err(Error::Unsupported("multi-centre or variable attachments"));
            }
            if atom.element == "*" || atom.display.variable.is_some() {
                return Err(atom_error(
                    atom.id,
                    &atom.element,
                    index,
                    AtomProblem::Query,
                ));
            }
            if mode == Mode::Strict && !closed_shell && atom.radical_electrons != 0 {
                return Err(Error::Unsupported("radicals"));
            }
        }
        if mode == Mode::Strict && part.bonds.iter().any(|b| !matches!(b.order, 1..=4)) {
            return Err(Error::Unsupported(
                "hydrogen, coordination, partial or quadruple bonds",
            ));
        }
        if mode == Mode::Relaxed && part.bonds.iter().any(|b| b.order == 0) {
            return Err(Error::Unsupported("hydrogen interaction bonds"));
        }
        // A drawing the ordinary preparation accepts keeps its checked graph,
        // hydrogens and stereo; otherwise Relaxed takes the drawn graph as is.
        let (mut molecule, fallback) = match molecular::prepare(&part) {
            Ok(molecule) => (molecule, false),
            Err(error) if mode == Mode::Strict => return Err(error.into()),
            Err(_) => (
                drawing_molecule(&part, molecular::drawing_graph(&part)?),
                true,
            ),
        };
        // Cap each drawn radical centre: its own hydrogen count plus one per
        // radical electron, fixed, on the detached graph only.
        let mut radicals = Vec::new();
        if closed_shell && !fallback {
            let state = &mut molecule.state;
            for (index, (atom, drawn)) in state.graph.atoms.iter_mut().zip(&part.atoms).enumerate()
            {
                // A metal or noble-gas radical has no hydride parent worth
                // building; it stays as drawn, so the shape rule sees it.
                if drawn.radical_electrons == 0
                    || atom.radical_electrons == 0
                    || reshiki_geometry::is_metal_atomic_number(u32::from(atom.atomic_number))
                    || matches!(atom.atomic_number, 2 | 10 | 18 | 36 | 54 | 86 | 118)
                {
                    continue;
                }
                let hydrogens = u32::from(atom.explicit_hydrogens)
                    + state
                        .valences
                        .get(index)
                        .map_or(0, |v| v.implicit_hydrogens);
                let added = atom.radical_electrons;
                atom.explicit_hydrogens =
                    u8::try_from(hydrogens + u32::from(added)).unwrap_or(u8::MAX);
                atom.no_implicit = true;
                atom.radical_electrons = 0;
                radicals.push(Radical {
                    atom: drawn.id,
                    label: format!("{}{}", drawn.element, index + 1),
                    electrons: added,
                });
            }
        }
        if molecule.state.graph.bonds.len() > capacity.bonds {
            return Err(Error::Capacity {
                kind: "bonds",
                count: molecule.state.graph.bonds.len(),
                limit: capacity.bonds,
            });
        }
        for (index, ((atom, id), drawn)) in molecule
            .state
            .graph
            .atoms
            .iter()
            .zip(&molecule.ids)
            .zip(&part.atoms)
            .enumerate()
        {
            let problem = |problem| atom_error(*id, &drawn.element, index, problem);
            if mode == Mode::Strict
                && ![1, 5, 6, 7, 8, 9, 14, 15, 16, 17, 33, 34, 35, 53].contains(&atom.atomic_number)
            {
                return Err(problem(AtomProblem::NoMmffParameters));
            }
            if mode == Mode::Strict && atom.radical_electrons != 0 {
                return Err(Error::Unsupported("radicals or incomplete valence"));
            }
            if !(-8..=8).contains(&atom.charge) || atom.isotope > 500 || atom.explicit_hydrogens > 8
            {
                return Err(problem(AtomProblem::OutOfRange));
            }
        }
        let enhanced = !molecule.state.metadata.groups.is_empty();
        let non_tetrahedral = molecule
            .state
            .metadata
            .atoms
            .iter()
            .any(|a| a.chiral_tag > 2)
            || molecule.state.metadata.bonds.iter().any(|b| b.stereo > 5);
        if mode == Mode::Strict && (enhanced || non_tetrahedral) {
            return Err(Error::Unsupported(
                "enhanced or non-tetrahedral stereochemistry",
            ));
        }
        let ids = molecule.ids.clone();
        let units = f64::from(source.drawing_style.molecular_units_per_angstrom());
        if !units.is_finite() || units <= 0. {
            return Err(Error::Coordinates("Invalid drawing scale"));
        }
        let drawing_positions = ids
            .iter()
            .map(|id| {
                let a = source
                    .atom(*id)
                    .ok_or(Error::Coordinates("Missing source atom"))?;
                Ok(Point3 {
                    x: f64::from(a.position.x) / units,
                    y: -f64::from(a.position.y) / units,
                    z: f64::from(a.depth) / units,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let mut materialized = source.clone();
        if !fallback {
            materialize_stereo(&molecule, &mut materialized, mode)?;
        }
        let skipped_checks = if mode == Mode::Relaxed {
            relaxed_skipped_checks(
                &part,
                &molecule,
                fallback,
                // Any drawn radical left uncapped, such as one on a metal.
                part.atoms.iter().any(|atom| {
                    atom.radical_electrons != 0 && !radicals.iter().any(|r| r.atom == atom.id)
                }),
                non_tetrahedral,
                enhanced,
            )
        } else {
            Vec::new()
        };
        if mode == Mode::Relaxed {
            molecule.state.metadata.groups.clear();
            for atom in &mut molecule.state.metadata.atoms {
                if atom.chiral_tag > 2 {
                    atom.chiral_tag = 0;
                    atom.chiral_permutation = None;
                }
            }
            for bond in &mut molecule.state.metadata.bonds {
                if bond.stereo > 5 {
                    bond.stereo = 0;
                    bond.stereo_atoms.clear();
                }
            }
        }
        materialized.validate().map_err(Error::Invalid)?;
        let has_metal = molecule
            .state
            .graph
            .atoms
            .iter()
            .any(|a| reshiki_geometry::is_metal_atomic_number(u32::from(a.atomic_number)));
        let prepared = Self {
            source: source.clone(),
            materialized,
            molecule,
            uff_coordination: HashMap::new(),
            ids,
            drawing_positions,
            units,
            mode,
            rough: false,
            skipped_checks,
            has_metal,
            radicals,
        };
        prepared.native_request(
            ForceField::default(),
            reshiki_geometry::Operation::Generate,
            None,
            &[],
            500,
        )?;
        Ok(prepared)
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn skipped_checks(&self) -> &[String] {
        &self.skipped_checks
    }
    /// Metal-containing drawings require UFF; parameter availability for other
    /// elements is checked by the native force field when it is requested.
    pub fn mmff_available(&self) -> bool {
        !self.has_metal
    }
    /// Metal centres with more than one available UFF geometry, in drawing order.
    pub fn uff_centers(&self) -> Vec<(u64, &'static str, Option<UffCoordination>)> {
        if self.mode != Mode::Relaxed {
            return Vec::new();
        }
        self.ids
            .iter()
            .zip(&self.molecule.state.graph.atoms)
            .filter_map(|(&id, atom)| {
                let symbol = UffCoordination::center_symbol(u32::from(atom.atomic_number))?;
                Some((id, symbol, self.uff_coordination.get(&id).copied()))
            })
            .collect()
    }
    /// Set a preview-only override by drawing ID. None restores automatic typing.
    pub fn set_uff_coordination(&mut self, id: u64, choice: Option<UffCoordination>) -> bool {
        if !self
            .uff_centers()
            .into_iter()
            .any(|(center, _, current)| center == id && current != choice)
        {
            return false;
        }
        if let Some(choice) = choice {
            self.uff_coordination.insert(id, choice);
        } else {
            self.uff_coordination.remove(&id);
        }
        true
    }
    pub fn ids(&self) -> &[u64] {
        &self.ids
    }
    /// Preserve the model's tetrahedral configuration at centres the drawing
    /// leaves undefined. Wavy single bonds leave both endpoints undefined.
    /// The inferred tags use this prepared graph's native neighbour order;
    /// neither the drawing nor already defined configurations are changed.
    /// Centres with no readable winding remain undefined. Inversion applies
    /// only to newly pinned centres. Errors leave the prepared molecule unchanged.
    pub fn pin_undefined_stereo(
        &mut self,
        positions: &HashMap<u64, Point3>,
        invert: bool,
    ) -> Result<StereoPinning, Error> {
        use crate::chemistry::{
            kekulize::Direction,
            stereo::{self, SpatialAnnotations, SpatialOptions, perception},
        };

        let mut inference = self.molecule.state.clone();
        let wavy: HashSet<_> = inference
            .graph
            .bonds
            .iter()
            .zip(&inference.directions)
            .zip(&inference.metadata.bonds)
            .filter(|((bond, direction), meta)| {
                bond.order == 1 && (**direction == Direction::Unknown || meta.unknown_stereo)
            })
            .flat_map(|((bond, _), _)| [bond.a, bond.b])
            .collect();
        for meta in &mut inference.metadata.atoms {
            meta.map_number = 0;
            meta.map_present = false;
        }
        for properties in &mut inference.properties.atoms {
            properties.cip_code = None;
            properties.cip_rank = None;
            properties.possible = None;
        }
        // This graph's bond annotations were already prepared. Retain them
        // while finding potential centres, including authoritative absence.
        let possible = perception::perceive_preserving_bonds(
            &inference,
            perception::Options {
                clean: false,
                force: true,
                flag_possible: true,
            },
            &vec![true; inference.graph.bonds.len()],
        )
        .map_err(Error::Invalid)?;
        let (centres, _) = perception::stereogenic_units(&possible).map_err(Error::Invalid)?;
        let undefined = centres
            .into_iter()
            .filter(|&i| {
                inference
                    .metadata
                    .atoms
                    .get(i)
                    .is_some_and(|meta| meta.chiral_tag == 0 || wavy.contains(&i))
            })
            .collect::<HashSet<_>>();
        if undefined.is_empty() {
            return Ok(StereoPinning::default());
        }
        // Unknown markers describe the drawing, while this pass explicitly
        // reads the current model. Clear them only in the detached input.
        inference.directions.fill(Direction::None);
        for meta in &mut inference.metadata.bonds {
            meta.unknown_stereo = false;
        }
        let conformer = stereo::wedging::Conformer {
            positions: self
                .ids
                .iter()
                .map(|id| {
                    positions
                        .get(id)
                        .copied()
                        .filter(|&point| valid_point(point))
                        .ok_or(Error::Coordinates("Missing or invalid model atom"))
                })
                .collect::<Result<_, _>>()?,
            is_3d: true,
        };
        let spatial = stereo::from_3d(
            &inference.graph,
            &inference.metadata,
            &inference.directions,
            Some(&conformer),
            &SpatialAnnotations {
                non_explicit: vec![None; self.ids.len()],
                done: None,
            },
            SpatialOptions {
                replace_existing: true,
                allow_nontetrahedral: false,
            },
        )
        .map_err(|error| Error::Invalid(error.to_string()))?;
        let mut metadata = self.molecule.state.metadata.clone();
        let mut pinning = StereoPinning::default();
        for (i, (meta, spatial)) in metadata
            .atoms
            .iter_mut()
            .zip(&spatial.metadata.atoms)
            .enumerate()
        {
            if !undefined.contains(&i) {
                continue;
            }
            let id = *self
                .ids
                .get(i)
                .ok_or(Error::Coordinates("Missing stereocenter atom"))?;
            let tag = spatial.chiral_tag;
            if matches!(tag, 1 | 2) {
                meta.chiral_tag = if invert { tag ^ 3 } else { tag };
                pinning.pinned.push(id);
            } else {
                meta.chiral_tag = 0;
                pinning.unpinned.push(id);
            }
            meta.chiral_permutation = None;
        }
        self.molecule.state.metadata = metadata;
        Ok(pinning)
    }
    /// Original drawing radicals whose geometry input was prepared without
    /// their drawn radical electrons. Drawing chemistry is retained exactly.
    pub fn radicals(&self) -> &[Radical] {
        &self.radicals
    }
    /// The same molecule without the drawing's retained depth, so ordinary
    /// generation embeds fresh conformers. Relaxed metal coordination can still
    /// use the drawing's planar positions as an approximate seed.
    /// Only for generation: [`Self::view_frame`] needs the depth.
    pub fn without_retained_depth(mut self) -> Self {
        for p in &mut self.drawing_positions {
            p.z = 0.;
        }
        self
    }
    /// A 3D model of this molecule from a generated conformer: drawing atoms
    /// by ID, then force-field hydrogens with their parents. The drawing and
    /// its atom identities are unchanged.
    pub fn model(&self, optimized: &Optimized) -> Result<crate::models3d::Model3d, Error> {
        let conformer = &optimized.conformer;
        conformer.validate(self.ids.len())?;
        let xyz = |p: &Point3| [p.x as f32, p.y as f32, p.z as f32];
        let atoms = self
            .ids
            .iter()
            .zip(&conformer.positions)
            .map(|(id, p)| crate::models3d::Placed {
                id: *id,
                xyz: xyz(p),
            })
            .collect();
        // Leave out the hydrogens that capped radical centres: the last ones
        // the worker added to each.
        let mut caps: HashMap<_, _> = self
            .radicals
            .iter()
            .map(|radical| (radical.atom, radical.electrons))
            .collect();
        let mut hydrogens = Vec::new();
        for (parent, p) in conformer
            .hydrogen_parents
            .iter()
            .zip(conformer.positions.iter().skip(self.ids.len()))
            .rev()
        {
            let parent = *self
                .ids
                .get(*parent)
                .ok_or(Error::Coordinates("Missing hydrogen parent"))?;
            if let Some(left) = caps.get_mut(&parent).filter(|left| **left > 0) {
                *left -= 1;
                continue;
            }
            hydrogens.push(crate::models3d::Hydrogen {
                parent,
                xyz: xyz(p),
            });
        }
        hydrogens.reverse();
        Ok(crate::models3d::Model3d::new(
            &self.source,
            atoms,
            hydrogens,
            optimized.force_field.into(),
        ))
    }
    /// The drawing flattened from `model` as it is turned now, like 3D
    /// optimize's projection: each atom at its projected place, keeping the
    /// drawing's scale and centre, with its depth retained.
    pub fn flattened(&self, model: &crate::models3d::Model3d) -> Result<Document, Error> {
        if model.is_stale(&self.source) {
            return Err(Error::Selection("Update the model first"));
        }
        let geometry: HashMap<_, _> = model
            .geometry_sources()
            .into_iter()
            .zip(&model.atoms)
            .filter_map(|(id, atom)| Some((id?, atom.xyz)))
            .collect();
        let positions = self
            .ids
            .iter()
            .map(|id| {
                let [x, y, z] = geometry
                    .get(id)
                    .ok_or(Error::Coordinates("Missing model atom"))?
                    .map(f64::from);
                Ok(Point3 { x, y, z })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let drawing = view::center(&self.drawing_positions)?;
        let frame = ViewFrame {
            rotation: Rotation::from_quaternion(model.rotation.map(f64::from)),
            model_center: view::center(&positions)?,
            drawing_center: crate::document::Point::new(
                (drawing.x * self.units) as f32,
                (-drawing.y * self.units) as f32,
            ),
            depth_center: 0.,
            units_per_angstrom: self.units,
        };
        let conformer = Conformer {
            original_atom_count: positions.len(),
            positions,
            hydrogen_parents: vec![],
        };
        self.document(&conformer, &frame)
    }
    pub fn index(&self, id: u64) -> Option<usize> {
        self.ids.iter().position(|a| *a == id)
    }
    pub fn source(&self) -> &Document {
        &self.source
    }
    /// Detached geometry input. In Relaxed mode this may contain an unchecked
    /// drawing graph and must not be used as validated chemical properties.
    pub fn molecule(&self) -> &Molecule {
        &self.molecule
    }
    pub fn view_frame(&self, conformer: &Conformer) -> Result<ViewFrame, Error> {
        conformer.validate(self.ids.len())?;
        ViewFrame::fitted(
            conformer
                .positions
                .get(..self.ids.len())
                .ok_or(Error::Coordinates("Missing original positions"))?,
            &self.drawing_positions,
            self.units,
        )
    }
    /// Produce a detached drawing; topology, identities and unrelated artwork
    /// are copied exactly, and temporary force-field H atoms never enter it.
    pub fn document(&self, conformer: &Conformer, frame: &ViewFrame) -> Result<Document, Error> {
        conformer.validate(self.ids.len())?;
        frame.validate()?;
        let mut document = self.materialized.clone();
        for (id, p) in self.ids.iter().zip(&conformer.positions) {
            let (xy, z) = frame.project(*p);
            if !xy.x.is_finite() || !xy.y.is_finite() || !z.is_finite() || z.abs() > 1_000_000. {
                return Err(Error::Coordinates(
                    "Projected coordinates exceed the drawing range",
                ));
            }
            let atom = document
                .atom_mut(*id)
                .ok_or(Error::Coordinates("Missing drawing atom"))?;
            atom.position = xy;
            atom.depth = z;
        }
        document.validate().map_err(Error::Invalid)?;
        Ok(document)
    }
    pub(crate) fn native_request(
        &self,
        field: ForceField,
        operation: reshiki_geometry::Operation,
        conformer: Option<&Conformer>,
        pins: &[Pin],
        iterations: u32,
    ) -> Result<reshiki_geometry::Request, Error> {
        let graph = &self.molecule.state.graph;
        let atoms = graph
            .atoms
            .iter()
            .zip(&self.molecule.state.metadata.atoms)
            .zip(&self.ids)
            .map(|((a, m), id)| reshiki_geometry::AtomInput {
                atomic_number: u32::from(a.atomic_number),
                uff_coordination: self.uff_coordination.get(id).copied(),
                isotope: u32::from(a.isotope),
                charge: i32::from(a.charge),
                explicit_h: u32::from(a.explicit_hydrogens),
                no_implicit: a.no_implicit,
                aromatic: a.aromatic,
                radical: u32::from(a.radical_electrons),
                chiral_tag: u32::from(m.chiral_tag),
            })
            .collect();
        // The prepared graph retains drawing bond insertion order. Therefore
        // its chiral tag is already relative to the exact native neighbor order.
        let bonds = graph
            .bonds
            .iter()
            .zip(&self.molecule.state.metadata.bonds)
            .map(|(b, m)| {
                let stereo_atoms = match m.stereo_atoms.as_slice() {
                    [] => None,
                    [a, c] => Some([*a, *c]),
                    _ => return Err(Error::Coordinates("Invalid stereo reference dimensions")),
                };
                Ok(reshiki_geometry::BondInput {
                    a: b.a,
                    b: b.b,
                    order: if b.aromatic {
                        12
                    } else {
                        match b.order {
                            5 => 17,
                            6 => 4,
                            order => u32::from(order),
                        }
                    },
                    aromatic: b.aromatic,
                    stereo: u32::from(m.stereo),
                    stereo_atoms,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let mut coordinates = if let Some(c) = conformer {
            c.validate(self.ids.len())?;
            c.positions.iter().map(|p| [p.x, p.y, p.z]).collect()
        } else if operation == reshiki_geometry::Operation::Generate
            && (self.mode == Mode::Relaxed && self.has_metal
                || self.drawing_positions.first().is_some_and(|first| {
                    self.drawing_positions
                        .iter()
                        .any(|p| (p.z - first.z).abs() > 1e-4)
                }))
        {
            // Retained XYZ is only a candidate: ordinary generation checks
            // dimensionality, physical geometry and stereo before adding H.
            // Relaxed metal coordination also accepts approximate planar input.
            self.drawing_positions
                .iter()
                .map(|p| [p.x, p.y, p.z])
                .collect()
        } else {
            Vec::new()
        };
        let mut fixed = HashSet::new();
        for pin in pins {
            if !valid_point(pin.position) || !fixed.insert(pin.atom) {
                return Err(Error::Coordinates("Invalid or duplicate pinned atom"));
            }
            let p = coordinates
                .get_mut(pin.atom)
                .ok_or(Error::Coordinates("Pinned atom is absent"))?;
            *p = [pin.position.x, pin.position.y, pin.position.z];
        }
        let mut fixed_atoms: Vec<_> = fixed.into_iter().collect();
        fixed_atoms.sort_unstable();
        // Evaluation uses the pinned coordinates, but has no fixed degrees of
        // freedom. Omit them before validation, which rejects Evaluate pins.
        if operation == reshiki_geometry::Operation::Evaluate {
            fixed_atoms.clear();
        }
        let request = reshiki_geometry::Request {
            relaxed: self.mode == Mode::Relaxed,
            rough: self.rough && operation == reshiki_geometry::Operation::Generate,
            atoms,
            bonds,
            field: field.native(),
            operation,
            ensemble: None,
            coordinates,
            fixed_atoms,
            conformers: 8,
            seed: DEFAULT_SEED,
            max_iterations: iterations,
        };
        request.validate().map_err(Error::Invalid)?;
        Ok(request)
    }

    /// Refuse, before any worker starts, drawings whose shape the UFF
    /// fallback gets wrong (3- or 4-coordinate f block, bonded noble gas),
    /// naming the atom, unless a rough start was requested. Only new geometry:
    /// existing coordinates stay usable.
    pub fn check_generation(&self) -> Result<(), Error> {
        let request = self.native_request(
            ForceField::Uff,
            reshiki_geometry::Operation::Generate,
            None,
            &[],
            500,
        )?;
        // UFF, the fallback for everything MMFF cannot type, ends at Lr.
        let refusal = request
            .atoms
            .iter()
            .position(|atom| atom.atomic_number > 103)
            .map(|index| (index, AtomProblem::NoParameters))
            .or_else(|| {
                if self.rough {
                    None
                } else {
                    reshiki_geometry::uff_shape_refusal(&request.atoms, &request.bonds)
                        .map(|(index, bonds)| (index, AtomProblem::WrongShape { bonds }))
                }
            });
        match refusal {
            Some((index, problem)) => {
                let atom = *self
                    .ids
                    .get(index)
                    .ok_or(Error::Coordinates("Missing refused atom"))?;
                let symbol = self.source.atom(atom).map_or("?", |a| a.element.as_str());
                Err(atom_error(atom, symbol, index, problem))
            }
            None => Ok(()),
        }
    }

    /// Build the editor's seeded request for a single starting geometry.
    pub fn generation_request(
        &self,
        field: ForceField,
        seed: i32,
    ) -> Result<reshiki_geometry::Request, Error> {
        self.check_generation()?;
        if !(0..=GENERATION_SEED_MAX).contains(&seed) {
            return Err(Error::Invalid(format!(
                "Generation seed must be between 0 and {GENERATION_SEED_MAX}"
            )));
        }
        let mut request =
            self.native_request(field, reshiki_geometry::Operation::Generate, None, &[], 500)?;
        request.seed = seed;
        request.validate().map_err(Error::Invalid)?;
        Ok(request)
    }

    /// Prepare a fresh embedding batch from the drawing's molecular graph.
    pub fn ensemble_request(
        &self,
        field: ForceField,
        seed: i32,
        count: u32,
        mode: Ensemble,
    ) -> Result<reshiki_geometry::Request, Error> {
        if self.mode == Mode::Relaxed {
            return Err(Error::Invalid(
                "Conformer search needs an ordinary organic structure".into(),
            ));
        }
        if !(1..=reshiki_geometry::MAX_CONFORMERS).contains(&count) {
            return Err(Error::Invalid(format!(
                "An ensemble batch needs 1–{} conformers",
                reshiki_geometry::MAX_CONFORMERS
            )));
        }
        let mut request = self.generation_request(field, seed)?;
        request.coordinates.clear();
        request.conformers = count;
        request.ensemble = Some(mode);
        request.max_iterations = ENSEMBLE_ITERATION_LIMIT;
        request.validate().map_err(Error::Invalid)?;
        Ok(request)
    }
}

pub(super) fn valid_point(p: Point3) -> bool {
    [p.x, p.y, p.z]
        .iter()
        .all(|v| v.is_finite() && v.abs() <= 1_000_000.)
}

fn drawing_molecule(document: &Document, graph: crate::chemistry::graph::Graph) -> Molecule {
    use crate::chemistry::{
        kekulize::Direction,
        ranking::Metadata,
        stereo::perception::{Properties, RingCache, State},
    };
    let metadata = Metadata::unspecified(&graph);
    let properties = Properties::unspecified(&graph);
    let directions = vec![Direction::None; graph.bonds.len()];
    Molecule {
        rdkit_version: crate::chemistry::RDKIT_VERSION,
        ids: document.atoms.iter().map(|atom| atom.id).collect(),
        positions: document
            .atoms
            .iter()
            .map(|atom| Point3 {
                x: f64::from(atom.position.x) / molecular::WORLD_PER_DEPICT_UNIT,
                y: -f64::from(atom.position.y) / molecular::WORLD_PER_DEPICT_UNIT,
                z: 0.,
            })
            .collect(),
        state: State {
            graph,
            metadata,
            directions,
            conformer: None,
            // No chemical caches are claimed for this structurally checked
            // drawing. Geometry uses only its graph and stereo metadata.
            valences: Vec::new(),
            conjugated: Vec::new(),
            hybridizations: Vec::new(),
            rings: RingCache::default(),
            properties,
        },
    }
}

fn relaxed_skipped_checks(
    document: &Document,
    molecule: &Molecule,
    fallback: bool,
    uncapped_radicals: bool,
    non_tetrahedral: bool,
    enhanced: bool,
) -> Vec<String> {
    let mut checks = Vec::new();
    if fallback {
        checks.push("Valence not checked".into());
    }
    // Preparation also turns single bonds from saturated donors to metals,
    // such as crown-ether O–K, into coordination bonds.
    if molecule
        .state
        .graph
        .bonds
        .iter()
        .any(|bond| bond.order == 5)
    {
        checks.push("Coordination bonds do not count toward ligand valence".into());
    }
    if uncapped_radicals {
        checks.push("Radicals taken as drawn".into());
    }
    // Double bonds count too: their drawn geometry defines E/Z.
    let drawn_stereo = document.atoms.iter().any(|atom| atom.stereo.is_some())
        || document.bonds.iter().any(|bond| {
            bond.order == 2
                || bond.stereo.is_some()
                || bond.order == 1
                    && !bond.projection
                    && crate::bonds::is_stereo_marker(&bond.display)
        });
    if fallback && drawn_stereo {
        checks.push("Drawn stereochemistry not enforced".into());
    }
    if non_tetrahedral {
        checks.push("Non-tetrahedral stereo ignored".into());
    }
    if enhanced {
        checks.push("Enhanced stereo groups ignored".into());
    }
    checks
}

fn component(source: &Document, selection: &[u64]) -> Result<HashSet<u64>, Error> {
    let atom_ids: HashSet<_> = source.atoms.iter().map(|a| a.id).collect();
    if atom_ids.is_empty() {
        return Err(Error::Selection("Draw a molecule first"));
    }
    let expanded = source.expand_abbreviation_selection(selection);
    if !expanded.is_empty() && expanded.iter().any(|id| !atom_ids.contains(id)) {
        return Err(Error::Selection("Select an atom or bond in one molecule"));
    }
    let first = expanded
        .first()
        .copied()
        .or_else(|| source.atoms.first().map(|a| a.id))
        .ok_or(Error::Selection("Draw a molecule first"))?;
    let component: HashSet<_> = crate::molecule_names::component(source, first)
        .into_iter()
        .collect();
    if expanded.is_empty() && component.len() != atom_ids.len() {
        return Err(Error::Selection("Select the molecule to convert to 3D"));
    }
    if expanded.iter().any(|id| !component.contains(id)) {
        return Err(Error::Selection("Select atoms or a bond in one molecule"));
    }
    Ok(component)
}

fn materialize_stereo(
    molecule: &Molecule,
    document: &mut Document,
    mode: Mode,
) -> Result<(), Error> {
    let graph = &molecule.state.graph;
    let mut neighbors = vec![Vec::new(); molecule.ids.len()];
    for b in &graph.bonds {
        let a = *molecule
            .ids
            .get(b.a)
            .ok_or(Error::Coordinates("Missing stereo atom"))?;
        let c = *molecule
            .ids
            .get(b.b)
            .ok_or(Error::Coordinates("Missing stereo atom"))?;
        neighbors
            .get_mut(b.a)
            .ok_or(Error::Coordinates("Missing stereo neighbors"))?
            .push(c);
        neighbors
            .get_mut(b.b)
            .ok_or(Error::Coordinates("Missing stereo neighbors"))?
            .push(a);
    }
    for ((id, meta), neighbors) in molecule
        .ids
        .iter()
        .zip(&molecule.state.metadata.atoms)
        .zip(neighbors)
    {
        let atom = document
            .atom_mut(*id)
            .ok_or(Error::Coordinates("Missing drawing stereocenter"))?;
        atom.stereo = match meta.chiral_tag {
            0 => None,
            1 | 2 => Some(AtomStereo {
                winding: if meta.chiral_tag == 1 { "cw" } else { "ccw" }.into(),
                neighbors,
            }),
            _ if mode == Mode::Relaxed => continue,
            _ => return Err(Error::Unsupported("non-tetrahedral stereo")),
        };
    }
    for (b, meta) in graph.bonds.iter().zip(&molecule.state.metadata.bonds) {
        if b.order != 2 {
            continue;
        }
        let a = *molecule
            .ids
            .get(b.a)
            .ok_or(Error::Coordinates("Missing stereo endpoint"))?;
        let c = *molecule
            .ids
            .get(b.b)
            .ok_or(Error::Coordinates("Missing stereo endpoint"))?;
        let bond = document
            .bonds
            .iter_mut()
            .find(|old| (old.a == a && old.b == c) || (old.a == c && old.b == a))
            .ok_or(Error::Coordinates("Missing drawing double bond"))?;
        bond.stereo = match meta.stereo {
            0 => None,
            1 => Some("any"),
            2 => Some("z"),
            3 => Some("e"),
            4 => Some("cis"),
            5 => Some("trans"),
            _ if mode == Mode::Relaxed => continue,
            _ => return Err(Error::Unsupported("nonstandard bond stereo")),
        }
        .map(str::to_owned);
        bond.stereo_atoms = meta
            .stereo_atoms
            .iter()
            .map(|i| {
                molecule
                    .ids
                    .get(*i)
                    .copied()
                    .ok_or(Error::Coordinates("Missing stereo control atom"))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        if bond.a != a {
            bond.stereo_atoms.reverse();
        }
        bond.stereo_authoritative = true;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
