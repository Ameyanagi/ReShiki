//! Geometry-only Rust solver. Calculations never replace the editor graph.
//! Coordinates are in angstroms, energies in kcal/mol, and gradients in
//! kcal/mol/angstrom. Call this synchronous API only in the disposable worker.
//!
//! COSMolKit \[COSMolKit\] supplies ETKDGv3 (Riniker & Landrum 2015; Wang et al. 2020)
//! \[Riniker2015ETKDG\] \[Wang2020ETKDGv3\], MMFF94 and MMFF94s (Halgren 1996, 1999)
//! \[Halgren1996MMFF\] \[Halgren1999MMFF94s\] and UFF (Rappé et al. 1992) \[Rappe1992UFF\].
//! Full references: docs/references/xtb.md.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, sync::Mutex};

/// Version of the independent force-field reference, not a runtime dependency.
pub const RDKIT_VERSION: &str = "2026.03.6";
pub const COSMOLKIT_VERSION: &str = "0.6.6";
/// Absolute structural safety ceiling, separate from machine-budget admission.
pub const MAX_ATOMS: usize = 640;
pub const MAX_COORDINATES: usize = 4096;
pub const MAX_BONDS: usize = 4096;
pub const MAX_CONFORMERS: u32 = 32;
pub const MAX_ITERATIONS: u32 = 10_000;
/// Maximum original-atom count times requested conformers for an ensemble.
pub const ENSEMBLE_ATOM_BUDGET: usize = 6400;

pub use reshiki_qcdata::is_metal_atomic_number;

/// Original atom capacity used by the default admission envelope.
const LEGACY_MAX_ATOMS: usize = 512;
/// Original bond capacity used by the default admission envelope.
const LEGACY_MAX_BONDS: usize = 2048;
/// Original coordinate capacity, independent of the current structural ceiling.
const LEGACY_MAX_COORDINATES: usize = 4096;
/// Heap anchor for the historical default atom capacity.
const REFERENCE_HEAP_BYTES: usize = 256 * 1024 * 1024;
/// Heap allowance per atom up to the historical capacity.
const HEAP_BYTES_PER_BASE_ATOM: usize = 512 * 1024;
/// Heap allowance per atom beyond the historical capacity.
const HEAP_BYTES_PER_EXTRA_ATOM: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capacity {
    pub atoms: usize,
    pub bonds: usize,
    pub coordinates: usize,
}
impl Default for Capacity {
    fn default() -> Self {
        Self {
            atoms: LEGACY_MAX_ATOMS,
            bonds: LEGACY_MAX_BONDS,
            coordinates: LEGACY_MAX_COORDINATES,
        }
    }
}
impl Capacity {
    /// Admission envelope retaining the historical 256 MiB / 512-atom anchor.
    /// Above that anchor, pair-table growth needs substantially more headroom:
    /// every additional original atom reserves 2 MiB, up to the validated ceiling.
    /// Eligibility does not guarantee optimization success or measured usage.
    pub fn for_heap(heap_bytes: usize) -> Self {
        let base = (heap_bytes / HEAP_BYTES_PER_BASE_ATOM).min(LEGACY_MAX_ATOMS);
        let additional = (heap_bytes.saturating_sub(REFERENCE_HEAP_BYTES)
            / HEAP_BYTES_PER_EXTRA_ATOM)
            .min(MAX_ATOMS - LEGACY_MAX_ATOMS);
        let atoms = base.saturating_add(additional).min(MAX_ATOMS);
        Self {
            atoms,
            bonds: atoms.saturating_mul(4).min(MAX_BONDS),
            coordinates: atoms.saturating_mul(8).min(MAX_COORDINATES),
        }
    }
    pub fn validate(self) -> Result<(), String> {
        if self.atoms == 0
            || self.atoms > MAX_ATOMS
            || self.bonds == 0
            || self.bonds > MAX_BONDS
            || self.coordinates < self.atoms
            || self.coordinates > MAX_COORDINATES
        {
            return Err("Geometry capacity exceeds the validated structural safety ceiling".into());
        }
        Ok(())
    }
}
// Keep deterministic seeded sampling isolated from concurrent solver calls.
static SOLVER_OPERATION: Mutex<()> = Mutex::new(());
mod cage;
mod solver;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::upper_case_acronyms)] // Preserve the scientific force-field names.
pub enum ForceField {
    MMFF94,
    #[serde(rename = "MMFF94s")]
    MMFF94s,
    UFF,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Operation {
    Generate,
    Relax,
    Evaluate,
}

/// Return every valid generated conformer, with optional force-field relaxation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum Ensemble {
    Minimized,
    Embedded,
}

/// A UFF parameter geometry, independent of the number of drawn ligands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UffCoordination {
    Tetrahedral,
    Octahedral,
}

impl UffCoordination {
    /// Only these metals have both geometries accessible through the pinned
    /// UFF typer. Some other elements ignore the supplied hybridization.
    pub fn center_symbol(atomic_number: u32) -> Option<&'static str> {
        match atomic_number {
            22 => Some("Ti"),
            26 => Some("Fe"),
            42 => Some("Mo"),
            75 => Some("Re"),
            _ => None,
        }
    }
}

/// Tetrahedral tags use RDKit's bond insertion order: 0 unspecified, 1 CW, 2 CCW.
/// The caller must translate its graph's neighbor order before setting a tag.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtomInput {
    pub atomic_number: u32,
    /// Absent for automatic typing and all strict requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uff_coordination: Option<UffCoordination>,
    pub isotope: u32,
    pub charge: i32,
    pub explicit_h: u32,
    pub no_implicit: bool,
    pub aromatic: bool,
    pub radical: u32,
    pub chiral_tag: u32,
}

/// `order` and `stereo` use RDKit enum values. The solver supports 1 single,
/// 2 double, 3 triple, and 12 aromatic in strict mode. Relaxed mode also accepts
/// 4 quadruple, 7 one-and-a-half, and 17 dative (a is donor, b is acceptor).
/// Stereo is 0 none, 1 unspecified, 2 Z, 3 E, 4 cis, or 5 trans. Its two
/// reference atom indices refer to neighbors of a and b, respectively.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BondInput {
    pub a: usize,
    pub b: usize,
    pub order: u32,
    pub aromatic: bool,
    pub stereo: u32,
    pub stereo_atoms: Option<[usize; 2]>,
}

/// UFF has only octahedral angle types for the f block and a square planar
/// xenon type: three- and four-coordinate f-block centres and bonded noble
/// gases therefore need a different geometry model.
pub fn uff_misshaped(atomic_number: u32, ligands: usize) -> bool {
    (matches!(atomic_number, 57..=71 | 89..=103) && matches!(ligands, 3 | 4))
        || (matches!(atomic_number, 2 | 10 | 18 | 36 | 54 | 86 | 118) && ligands > 0)
}

/// Return the first drawn atom whose bonded shape UFF cannot model correctly.
/// Bond orders do not change the drawn coordination count. Hydrogens on the
/// atom add to it. Call after validating the bond endpoints.
pub fn uff_shape_refusal(atoms: &[AtomInput], bonds: &[BondInput]) -> Option<(usize, usize)> {
    let mut counts = vec![0; atoms.len()];
    for bond in bonds {
        counts[bond.a] += 1;
        counts[bond.b] += 1;
    }
    atoms
        .iter()
        .zip(counts)
        .enumerate()
        .find_map(|(index, (atom, bonded))| {
            // Hydrogens written on the atom, as in [CeH3], are ligands too.
            let count = bonded + atom.explicit_h as usize;
            uff_misshaped(atom.atomic_number, count).then_some((index, count))
        })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// Opt in to permissive valence handling and approximate coordination UFF.
    #[serde(default, skip_serializing_if = "is_false")]
    pub relaxed: bool,
    /// A rough start for a quantum-chemical refinement: shapes UFF gets wrong are
    /// built anyway, with those centres' ligands spread out in 3D instead of refused.
    #[serde(default, skip_serializing_if = "is_false")]
    pub rough: bool,
    pub atoms: Vec<AtomInput>,
    pub bonds: Vec<BondInput>,
    pub field: ForceField,
    pub operation: Operation,
    /// Ensembles require strict generation without starting coordinates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ensemble: Option<Ensemble>,
    /// Generate accepts either no coordinates or an optional original-atom 3D
    /// starting geometry. Relax/Evaluate require original+added-H coordinates.
    pub coordinates: Vec<[f64; 3]>,
    pub fixed_atoms: Vec<usize>,
    pub conformers: u32,
    pub seed: i32,
    pub max_iterations: u32,
}

/// One valid generated conformer, in embedding conformer-ID order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnsembleMember {
    pub coordinates: Vec<[f64; 3]>,
    pub energy: f64,
    pub converged: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    pub coordinates: Vec<[f64; 3]>,
    /// One original parent index for each hydrogen appended after original_count.
    pub hydrogen_parents: Vec<usize>,
    pub original_count: usize,
    pub initial_energy: f64,
    /// Force-field energy, measured before spreading ligands for a rough start.
    pub energy: f64,
    pub gradient: Option<Vec<[f64; 3]>>,
    /// Whether the force-field minimization converged before any ligand spread.
    pub converged: bool,
    pub field: ForceField,
    pub diagnostics: Vec<String>,
    /// All valid generated candidates; top-level fields retain the lowest energy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ensemble: Vec<EnsembleMember>,
    /// Disclosed force-field, preparation and rough-start approximations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approximations: Vec<String>,
}

fn valid_coordinate(p: &[f64; 3]) -> bool {
    p.iter().all(|x| x.is_finite() && x.abs() <= 1_000_000.0)
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Request {
    pub fn validate_capacity(&self, capacity: Capacity) -> Result<(), String> {
        capacity.validate()?;
        if self.atoms.len() > capacity.atoms
            || self.bonds.len() > capacity.bonds
            || self.coordinates.len() > capacity.coordinates
        {
            return Err("Geometry request exceeds its machine-budget capacity".into());
        }
        self.validate()
    }
    pub fn validate(&self) -> Result<(), String> {
        let n = self.atoms.len();
        if n == 0 || n > MAX_ATOMS || self.bonds.len() > MAX_BONDS {
            return Err("Geometry atom/bond limit exceeded".into());
        }
        if self.conformers == 0
            || self.conformers > MAX_CONFORMERS
            || self.max_iterations == 0
            || self.max_iterations > MAX_ITERATIONS
            || self.seed < 0
            || (self.operation == Operation::Generate
                && i64::from(self.seed) + i64::from(self.conformers) > i64::from(i32::MAX))
        {
            return Err("Invalid geometry sampling/minimization limits".into());
        }
        if self.ensemble.is_some() {
            if self.relaxed || self.operation != Operation::Generate || !self.coordinates.is_empty()
            {
                return Err(
                    "Geometry ensembles require strict generation without starting coordinates"
                        .into(),
                );
            }
            if n.saturating_mul(self.conformers as usize) > ENSEMBLE_ATOM_BUDGET {
                return Err("Geometry ensemble atom/conformer budget exceeded".into());
            }
        }
        if self.rough && self.operation != Operation::Generate {
            return Err("Rough geometry starts require generation".into());
        }
        if self.atoms.iter().any(|a| {
            a.atomic_number == 0
                || a.atomic_number > 118
                || a.isotope > 500
                || !(-16..=16).contains(&a.charge)
                || a.explicit_h > 8
                || a.radical > 8
                || a.chiral_tag > 2
        }) {
            return Err("Invalid geometry atom input".into());
        }
        for (index, atom) in self.atoms.iter().enumerate() {
            if let Some(choice) = atom.uff_coordination {
                if !self.relaxed || self.field != ForceField::UFF {
                    return Err("Coordination overrides require relaxed UFF geometry".into());
                }
                if UffCoordination::center_symbol(atom.atomic_number).is_none() {
                    let symbol = cosmolkit_core::rdkit_element_symbol(atom.atomic_number as u8)
                        .unwrap_or("?");
                    return Err(format!(
                        "{symbol}{} does not support a {choice:?} UFF override",
                        index + 1
                    ));
                }
            }
        }
        let mut edges = BTreeSet::new();
        for b in &self.bonds {
            if b.a >= n
                || b.b >= n
                || b.a == b.b
                || !(matches!(b.order, 1 | 2 | 3 | 12 | 17)
                    || (self.relaxed && matches!(b.order, 4 | 7)))
                || b.stereo > 5
                || !edges.insert((b.a.min(b.b), b.a.max(b.b)))
            {
                return Err("Invalid geometry bond input".into());
            }
            if b.stereo > 1 && (b.order != 2 || b.stereo_atoms.is_none()) {
                return Err("Specified double-bond stereo requires two reference atoms".into());
            }
            if let Some([a, c]) = b.stereo_atoms
                && (a >= n || c >= n || a == c || a == b.a || a == b.b || c == b.a || c == b.b)
            {
                return Err("Invalid geometry stereo reference".into());
            }
        }
        for b in &self.bonds {
            if let Some([a, c]) = b.stereo_atoms
                && (!edges.contains(&(a.min(b.a), a.max(b.a)))
                    || !edges.contains(&(c.min(b.b), c.max(b.b))))
            {
                return Err("Geometry stereo references must be bonded neighbors".into());
            }
        }
        if self.coordinates.len() > MAX_COORDINATES
            || (self.operation != Operation::Generate
                && !self.coordinates.iter().all(valid_coordinate))
        {
            return Err("Invalid geometry coordinate input".into());
        }
        match self.operation {
            Operation::Generate if !self.fixed_atoms.is_empty() => {
                return Err("Geometry generation cannot receive fixed atoms".into());
            }
            Operation::Generate if !self.coordinates.is_empty() && self.coordinates.len() != n => {
                return Err("Geometry generation seed requires original-atom coordinates".into());
            }
            Operation::Relax | Operation::Evaluate if self.coordinates.len() < n => {
                return Err("Geometry operation requires original and added-H coordinates".into());
            }
            Operation::Evaluate if !self.fixed_atoms.is_empty() => {
                return Err("Energy evaluation does not accept fixed atoms".into());
            }
            _ => (),
        }
        let fixed: BTreeSet<_> = self.fixed_atoms.iter().copied().collect();
        if fixed.len() != self.fixed_atoms.len()
            || fixed.iter().any(|&i| i >= self.coordinates.len())
        {
            return Err("Invalid or duplicate fixed geometry atom".into());
        }
        Ok(())
    }
}

/// Execute one bounded operation using COSMolKit's Rust force fields and
/// distance geometry, using the historical 256 MiB heap allowance to cap
/// conformer concurrency. Only owned data leaves the disposable worker.
pub fn solve(request: &Request) -> Result<Response, String> {
    solve_with_heap_budget(request, REFERENCE_HEAP_BYTES)
}

/// Execute one operation with conformer concurrency limited by the configured
/// worker heap budget. The caller must enforce the allocation budget itself.
pub fn solve_with_heap_budget(request: &Request, heap_bytes: usize) -> Result<Response, String> {
    request.validate()?;
    let _guard = SOLVER_OPERATION
        .lock()
        .map_err(|_| "Geometry solver lock poisoned")?;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        solver::solve(request, heap_bytes)
    }))
    .map_err(|_| "Rust geometry solver panicked".to_owned())?
}

#[cfg(test)]
mod tests;
