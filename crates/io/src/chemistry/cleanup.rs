//! Selection-preserving cleanup, detached from the two-dimensional solver.
//! The caller supplies native-order conformers, then analyzes the verified
//! original-precision molecule. No partial drawing is ever published on error.
mod numeric;
mod warnings;
use super::{
    cdxml::native_hypot,
    depict::geometry::{Coordinates, Point as NativePoint},
    document::{self as molecular, Molecule},
    kekulize::Direction,
    smiles::write,
    stereo::{Point3, cip::label, wedging},
};
use crate::{
    cleanup::{Options, Orientation, Scope},
    document::Document,
    models3d,
};
use std::collections::{HashMap, HashSet};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Cleanup selection contains unavailable atoms")]
    Selection,
    #[error("Select atoms to clean up")]
    Select,
    #[error("Draw or select a molecule first")]
    Empty,
    #[error("Switch to 2D to clean up the drawing")]
    ShownIn3d,
    #[error("Invalid abbreviation in cleanup drawing")]
    Abbreviation,
    #[error("Cleanup could not preserve the fixed atoms; choose Selected molecules")]
    Fixed,
    #[error("Cleanup could not preserve stereochemistry; try including the whole molecule")]
    ChemistryChanged,
    #[error("Cleanup could not preserve stereochemistry; drawing unchanged")]
    ChemistryChangedWhole,
    #[error("Cleanup could not preserve visible stereochemistry; include the whole molecule")]
    VisibleChanged,
    #[error("Cleanup could not preserve visible stereochemistry; drawing unchanged")]
    VisibleChangedWhole,
    #[error("Cleanup layout dimensions, identities, or coordinates changed")]
    Layout,
    #[error("Cleanup exceeds its atom, bond, selection, or work limit")]
    Limit,
    #[error("Invalid cleanup drawing: {0}")]
    Document(String),
    #[error(transparent)]
    Chemistry(#[from] molecular::Error),
    #[error(transparent)]
    Smiles(#[from] write::Error),
    #[error("Cleanup rewedge failed: {0}")]
    Wedge(String),
}
impl Error {
    /// Original public chemical diagnostics, retaining this error's typed cause.
    /// Native implementation assertions use truthful Rust messages instead.
    pub(crate) fn diagnostic(&self) -> String {
        if let Self::Chemistry(error) = self
            && let Some(message) = warnings::native_message(error)
        {
            return message;
        }
        self.to_string()
    }
}
type Result<T> = std::result::Result<T, Error>;

struct Part {
    base: Document,
    molecule: Molecule,
    identity: Identity,
    moving: HashSet<u64>,
    fixed: Coordinates,
    /// The target bond length in layout units.
    bond_length: f64,
}

/// One Compute2DCoords call, before cleanup's rigid orientation. The solver
/// must preserve atom order and use the fixed map unchanged. Coordination
/// templates use the requested bond length, independently of previous calls.
#[derive(serde::Serialize)]
pub struct LayoutRequest<'a> {
    pub molecule: &'a Molecule,
    pub fixed: &'a Coordinates,
    pub bond_length: f64,
    pub canonical_orientation: bool,
    pub use_ring_templates: bool,
    pub force_rdkit: bool,
}

pub struct Prepared {
    source: Document,
    options: Options,
    parts: Vec<Part>,
    deferred_error: Option<Error>,
    preserved_attachments: usize,
    /// Molecules shown only as 3D models, whose hidden drawing stays.
    shown_in_3d: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisPolicy {
    Required,
    /// Only original chemistry failures may become warnings. Helper discovery,
    /// transport, cancellation, resource failures and invariant errors propagate.
    SelectedChemistry,
    /// Semantic attachment components retain their original geometry and graph.
    /// Ordinary molecular identifiers cannot represent their target lists.
    RetainedAttachments,
}

/// A complete atomic edit. `molecule` retains f64 positions from the original
/// internal drawing, before the final response narrows its document to f32.
#[derive(Debug)]
pub struct Cleaned {
    pub document: Document,
    pub molecule: Option<Molecule>,
    pub warnings: Vec<String>,
    pub analysis_policy: AnalysisPolicy,
    /// The original typed chemistry failure behind an optional analysis warning.
    pub analysis_failure: Option<molecular::Error>,
}

fn pair(a: u64, b: u64) -> (u64, u64) {
    (a.min(b), a.max(b))
}
#[derive(Debug, PartialEq, Eq)]
struct Identity {
    smiles: String,
    axes: Vec<(u64, u64, Option<String>)>,
}

fn identity(molecule: &Molecule) -> Result<Identity> {
    let smiles = write::write(&molecule.state, Default::default())?.text;
    let mut axes = Vec::new();
    let axes_to_check: Vec<_> = molecule
        .state
        .metadata
        .bonds
        .iter()
        .enumerate()
        .filter_map(|(i, bond)| matches!(bond.stereo, 6 | 7).then_some(i))
        .collect();
    if !axes_to_check.is_empty() {
        // Plain SMILES omits axial chirality. Verify precisely those bonds.
        let labeled = label::assign(
            &molecule.state,
            &label::Options {
                bonds: Some(axes_to_check),
                ..Default::default()
            },
        )
        .map_err(molecular::Error::from)?;
        for (i, (bond, metadata)) in labeled
            .state
            .graph
            .bonds
            .iter()
            .zip(&labeled.state.metadata.bonds)
            .enumerate()
        {
            if matches!(metadata.stereo, 6 | 7) {
                let a = *molecule.ids.get(bond.a).ok_or(Error::Layout)?;
                let b = *molecule.ids.get(bond.b).ok_or(Error::Layout)?;
                let code = labeled
                    .state
                    .properties
                    .bond_codes
                    .get(i)
                    .ok_or(Error::Layout)?
                    .clone();
                let (a, b) = pair(a, b);
                axes.push((a, b, code));
            }
        }
        axes.sort_unstable();
    }
    Ok(Identity { smiles, axes })
}
fn positions(document: &Document) -> Vec<Point3> {
    document
        .atoms
        .iter()
        .map(|a| Point3 {
            x: f64::from(a.position.x) / 28.,
            y: -f64::from(a.position.y) / 28.,
            z: 0.,
        })
        .collect()
}

/// Validate the app drawing and selection, then prepare only affected chemical
/// components. An invalid unselected molecule must not prevent selected cleanup.
pub fn prepare(source: &Document, options: Options, selection: &[u64]) -> Result<Prepared> {
    if source.atoms.len() > 100_000 || source.bonds.len() > 300_000 || selection.len() > 1_000_000 {
        return Err(Error::Limit);
    }
    source.validate().map_err(Error::Document)?;
    let indices: HashMap<_, _> = source
        .atoms
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id, i))
        .collect();
    let mut selected: HashSet<_> = selection.iter().copied().collect();
    if selected.iter().any(|id| !indices.contains_key(id)) {
        return Err(Error::Selection);
    }
    if options.scope != Scope::Drawing && selected.is_empty() {
        return Err(Error::Select);
    }
    for group in &source.abbreviations {
        if group.members.iter().any(|id| selected.contains(id)) {
            selected.extend(group.members.iter().copied());
        }
    }
    let mut adjacent = vec![Vec::new(); source.atoms.len()];
    // Haptic groups connect through target membership, not covalent bonds.
    // Keep that component intact without inventing metal–carbon bonds.
    for (count, (a, b)) in crate::attachments::edges(source).enumerate() {
        if count >= 600_000 {
            return Err(Error::Limit);
        }
        let a = *indices.get(&a).ok_or(Error::Layout)?;
        let b = *indices.get(&b).ok_or(Error::Layout)?;
        adjacent.get_mut(a).ok_or(Error::Layout)?.push(b);
        adjacent.get_mut(b).ok_or(Error::Layout)?.push(a);
    }
    let mut owners = vec![None; source.atoms.len()];
    let mut bases = Vec::<Document>::new();
    for start in 0..source.atoms.len() {
        if owners.get(start).ok_or(Error::Layout)?.is_some() {
            continue;
        }
        let owner = bases.len();
        bases.push(Document {
            version: source.version,
            atom_labels: source.atom_labels.clone(),
            drawing_style: source.drawing_style.clone(),
            ..Default::default()
        });
        let mut pending = vec![start];
        *owners.get_mut(start).ok_or(Error::Layout)? = Some(owner);
        while let Some(index) = pending.pop() {
            for &other in adjacent.get(index).ok_or(Error::Layout)? {
                let slot = owners.get_mut(other).ok_or(Error::Layout)?;
                if slot.is_none() {
                    *slot = Some(owner);
                    pending.push(other);
                }
            }
        }
    }
    let owner = |id: u64| -> Result<usize> {
        let index = *indices.get(&id).ok_or(Error::Layout)?;
        owners.get(index).copied().flatten().ok_or(Error::Layout)
    };
    for atom in &source.atoms {
        bases
            .get_mut(owner(atom.id)?)
            .ok_or(Error::Layout)?
            .atoms
            .push(atom.clone());
    }
    for bond in &source.bonds {
        bases
            .get_mut(owner(bond.a)?)
            .ok_or(Error::Layout)?
            .bonds
            .push(bond.clone());
    }
    for group in &source.abbreviations {
        let component = owner(group.anchor)?;
        if group
            .members
            .iter()
            .any(|id| owner(*id).ok() != Some(component))
        {
            return Err(Error::Abbreviation);
        }
        bases
            .get_mut(component)
            .ok_or(Error::Layout)?
            .abbreviations
            .push(group.clone());
    }
    let mut parts = Vec::new();
    let mut deferred_error = None;
    let mut preserved_attachments = 0;
    let mut shown_in_3d = 0;
    for base in bases {
        if options.scope != Scope::Drawing && !base.atoms.iter().any(|a| selected.contains(&a.id)) {
            continue;
        }
        // A molecule shown only as a 3D model keeps its hidden 2D drawing.
        if base.atoms.iter().any(|a| models3d::hides(source, a.id)) {
            shown_in_3d += 1;
            continue;
        }
        // The ordinary solver and its identity check cannot represent ALL/ANY
        // attachment semantics. Preserve the entire connected structure while
        // allowing independent ordinary molecules to be cleaned normally.
        if crate::attachments::present(&base) {
            preserved_attachments += 1;
            continue;
        }
        let moving: HashSet<_> = base
            .atoms
            .iter()
            .filter(|a| options.scope != Scope::SelectedAtoms || selected.contains(&a.id))
            .map(|a| a.id)
            .collect();
        let prepared = molecular::prepare(&base)
            .map_err(Error::from)
            .and_then(|molecule| {
                let identity = identity(&molecule)?;
                Ok((molecule, identity))
            });
        let (molecule, identity) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                // Earlier components still undergo layout and stereo checks
                // before the original loop reaches this chemistry failure.
                deferred_error = Some(error);
                break;
            }
        };
        let fixed = molecule
            .ids
            .iter()
            .zip(&molecule.positions)
            .enumerate()
            .filter(|(_, (id, _))| !moving.contains(id))
            .map(|(i, (_, p))| (i, NativePoint { x: p.x, y: p.y }))
            .collect();
        // Keep the drawing's size by default, as ChemDraw does. The style's
        // length also applies in RDKit parity mode and to molecules without bonds.
        let style = f64::from(source.drawing_style.bond_length_world) / 28.;
        let bond_length = if !options.style_bond_length && molecular::refine() {
            median_bond(&molecule.state, &molecule.positions).unwrap_or(style)
        } else {
            style
        };
        parts.push(Part {
            base,
            molecule,
            identity,
            moving,
            fixed,
            bond_length,
        });
    }
    if parts.is_empty() && deferred_error.is_none() && preserved_attachments == 0 {
        return Err(if shown_in_3d == 0 {
            Error::Empty
        } else {
            Error::ShownIn3d
        });
    }
    Ok(Prepared {
        source: source.clone(),
        options,
        parts,
        deferred_error,
        preserved_attachments,
        shown_in_3d,
    })
}

/// RDKit's bond length, the scale of its ring templates. They ignore the
/// requested length, so a layout with at most one fixed atom is drawn at
/// this length and scaled about that atom.
const TEMPLATE_BOND_LENGTH: f64 = 1.5;

impl Part {
    fn request(&self) -> LayoutRequest<'_> {
        LayoutRequest {
            molecule: &self.molecule,
            fixed: &self.fixed,
            bond_length: if self.fixed.len() < 2 && molecular::refine() {
                TEMPLATE_BOND_LENGTH
            } else {
                self.bond_length
            },
            canonical_orientation: false,
            use_ring_templates: true,
            force_rdkit: true,
        }
    }
}

/// The underlying bond length of a coordinated ring, in layout units.
/// A projected Cp shortens every edge except the one across its axis.
fn ring_bond(doc: &Document) -> Option<f64> {
    let longest = |ring: [u64; 5]| {
        let points: Vec<_> = ring
            .iter()
            .filter_map(|&id| Some(doc.atom(id)?.position))
            .collect();
        points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(a, b)| f64::from(a.distance(*b)) / molecular::WORLD_PER_DEPICT_UNIT)
            .max_by(f64::total_cmp)
    };
    // A stretched atom in one ring does not enlarge a sandwich.
    crate::attachments::cp::recognize(doc)
        .iter()
        .filter_map(|cp| longest(cp.ring))
        .min_by(f64::total_cmp)
        .or_else(|| {
            // The contact lists follow donation order. Measure real ring
            // edges, never the diagonal between consecutive donor IDs.
            crate::scene::pi_contacts(doc)
                .iter()
                .filter(|f| f.cyclic)
                .filter_map(|f| {
                    doc.bonds
                        .iter()
                        .filter(|b| f.donors.contains(&b.a) && f.donors.contains(&b.b))
                        .filter_map(|b| {
                            Some(
                                f64::from(
                                    doc.atom(b.a)?.position.distance(doc.atom(b.b)?.position),
                                ) / molecular::WORLD_PER_DEPICT_UNIT,
                            )
                        })
                        .max_by(f64::total_cmp)
                })
                .min_by(f64::total_cmp)
        })
        .or_else(|| {
            crate::engine::expanded_ring_bond(doc)
                .map(|length| f64::from(length) / molecular::WORLD_PER_DEPICT_UNIT)
        })
}

/// The median bond length; a stretched bond does not change it. The longer
/// contacts of a coordination centre count only when there are no other bonds.
fn median_bond(state: &super::stereo::perception::State, points: &[Point3]) -> Option<f64> {
    median_ligand_bond(state, points).or_else(|| median_length(state.graph.bonds.iter(), points))
}

/// Only the ligand skeleton sets the scale. Metal contacts and the
/// deliberately elongated terminal C≡O/C≡N labels would grow on each cleanup.
fn median_ligand_bond(state: &super::stereo::perception::State, points: &[Point3]) -> Option<f64> {
    use crate::engine::coordination_layout::is_metal;
    let atoms = &state.graph.atoms;
    let metals: HashSet<_> = (0..atoms.len()).filter(|&i| is_metal(state, i)).collect();
    let bonds = &state.graph.bonds;
    if metals.is_empty() {
        return median_length(bonds.iter(), points);
    }
    let donors: HashSet<_> = bonds
        .iter()
        .filter(|b| b.order == 5 && metals.contains(&b.b))
        .filter_map(|b| {
            atoms
                .get(b.a)
                .filter(|a| a.atomic_number == 6 && a.charge == -1)
                .map(|_| b.a)
        })
        .collect();
    let skeleton = bonds.iter().filter(|b| {
        !metals.contains(&b.a)
            && !metals.contains(&b.b)
            && !(b.order == 3 && (donors.contains(&b.a) || donors.contains(&b.b)))
    });
    // A single stretched ligand bond is not a reliable scale for a metal star.
    if skeleton.clone().take(2).count() < 2 {
        return None;
    }
    median_length(skeleton, points)
}

fn median_length<'a>(
    bonds: impl Iterator<Item = &'a super::graph::Bond>,
    points: &[Point3],
) -> Option<f64> {
    let mut lengths: Vec<_> = bonds
        .filter_map(|b| {
            let (a, b) = (points.get(b.a)?, points.get(b.b)?);
            Some((b.x - a.x).hypot(b.y - a.y))
        })
        .filter(|l| *l > 0.)
        .collect();
    median(&mut lengths)
}

pub(crate) fn median(lengths: &mut [f64]) -> Option<f64> {
    lengths.sort_by(f64::total_cmp);
    let half = lengths.len() / 2;
    let upper = *lengths.get(half)?;
    let lower = if lengths.len().is_multiple_of(2) {
        *lengths.get(half - 1)?
    } else {
        upper
    };
    Some((lower + upper) / 2.)
}

impl Prepared {
    /// Requests before the first component preparation failure. Always call
    /// `finish`, including for an empty iterator: a later error is retained so
    /// earlier components undergo their native-order geometry/stereo checks.
    pub fn requests(&self) -> impl ExactSizeIterator<Item = LayoutRequest<'_>> {
        self.parts.iter().map(Part::request)
    }

    pub fn finish(self, layouts: Vec<Vec<Point3>>) -> Result<Cleaned> {
        if layouts.len() > self.parts.len() {
            return Err(Error::Layout);
        }
        let mut layouts = layouts.into_iter();
        self.finish_with(|_| layouts.next().ok_or(Error::Layout))
    }

    /// Lay out and verify each component before starting the next one. This
    /// preserves the original first failure when a later solver call could fail.
    /// Callback errors remain typed and no intermediate drawing is published.
    pub fn finish_with<E>(
        self,
        mut compute: impl FnMut(LayoutRequest<'_>) -> std::result::Result<Vec<Point3>, E>,
    ) -> std::result::Result<Cleaned, E>
    where
        E: From<Error>,
    {
        let mut result = self.source;
        let mut result_positions = positions(&result);
        let atom_indices: HashMap<_, _> = result
            .atoms
            .iter()
            .enumerate()
            .map(|(i, a)| (a.id, i))
            .collect();
        let bond_indices: HashMap<_, _> = result
            .bonds
            .iter()
            .enumerate()
            .map(|(i, b)| (pair(b.a, b.b), i))
            .collect();
        let mut cip_warning = None;
        let mut coordination_warning = None;
        let mut crossed = 0usize;
        let mut wavy = 0usize;
        let mut work = 50_000_000usize;
        let (mut crowded, mut stuck) = (0usize, 0usize);
        for part in self.parts {
            let mut layout = compute(part.request())?;
            if layout.len() != part.molecule.ids.len()
                || layout
                    .iter()
                    .any(|p| !p.x.is_finite() || !p.y.is_finite() || p.z != 0.)
            {
                return Err(Error::Layout.into());
            }
            let refine = molecular::refine();
            if part.fixed.len() < 2
                && refine
                && let Some(median) = median_bond(&part.molecule.state, &layout)
            {
                let scale = part.bond_length / median;
                let pivot = part
                    .fixed
                    .keys()
                    .next()
                    .and_then(|&index| layout.get(index).copied())
                    .unwrap_or_default();
                for point in &mut layout {
                    point.x = pivot.x + (point.x - pivot.x) * scale;
                    point.y = pivot.y + (point.y - pivot.y) * scale;
                }
            }
            super::layout_refinement::exterior_terminals(
                &part.molecule.state,
                &mut layout,
                &part.fixed,
            );
            // Rebuild the coordination sphere after median-length normalization.
            // A collapsed set of contacts must not set its own label clearance.
            let coordinated = refine
                && part.fixed.is_empty()
                && self.options.layout == crate::cleanup::Layout::Automatic
                && part
                    .base
                    .atoms
                    .iter()
                    .any(crate::joining::coordination_metal)
                && !part
                    .base
                    .atoms
                    .iter()
                    .any(|a| a.depth != 0. || !a.centroid.is_empty())
                && !part.base.bonds.iter().any(|b| {
                    let assigned = b.projection
                        && [b.a, b.b].iter().any(|&id| {
                            part.base
                                .atom(id)
                                .and_then(|a| a.stereo.as_ref())
                                .and_then(|s| s.coordination())
                                .is_some()
                        });
                    // The coordination solver checks ligand stereo markers
                    // against the prepared atom tags before moving anything.
                    b.projection && !assigned
                })
                && {
                    let mut style = part.base.drawing_style.clone();
                    // Preserve enlarged ligand skeletons without feeding the
                    // longer metal contacts back into the next cleanup.
                    if !self.options.style_bond_length
                        && let Some(length) = ring_bond(&part.base).or_else(|| {
                            median_ligand_bond(&part.molecule.state, &part.molecule.positions)
                        })
                    {
                        style.bond_length_world = style
                            .bond_length_world
                            .max((length * molecular::WORLD_PER_DEPICT_UNIT) as f32);
                    }
                    // Draw every ligand at the size used around the metal.
                    let scale = f64::from(style.bond_length_world)
                        / (part.bond_length * molecular::WORLD_PER_DEPICT_UNIT);
                    let mut spread = layout.clone();
                    for point in &mut spread {
                        point.x *= scale;
                        point.y *= scale;
                    }
                    let done = crate::engine::coordination_layout::refine(
                        &part.molecule.state,
                        &mut spread,
                        &style,
                        Some((&part.base, &part.molecule.ids)),
                    )
                    .is_some();
                    if done {
                        layout = spread;
                    }
                    done
                };
            numeric::orient(
                &part.molecule.positions,
                &mut layout,
                &part.fixed,
                self.options.orientation() == Orientation::Keep,
            )?;
            let free = part.fixed.is_empty() && refine && !coordinated;
            // Keep and Free stand six-membered rings upright, like a new
            // depiction; upright rings set the orientation, so straightening
            // the rest would only tilt them. IUPAC sets its own rotation.
            let upright = free
                && self.options.orientation() != Orientation::Iupac
                && super::layout_refinement::upright_rings(&part.molecule.state, &mut layout);
            if part.fixed.len() < 2 && refine && !upright && !coordinated {
                let pivot = part.fixed.keys().next().copied();
                super::layout_refinement::straighten(&part.molecule.state, &mut layout, pivot);
            }
            if free {
                match self.options.orientation() {
                    Orientation::Keep => {}
                    Orientation::Free => super::layout_refinement::conventional_orientation(
                        &part.molecule.state,
                        &mut layout,
                    ),
                    Orientation::Iupac => super::layout_refinement::iupac_orientation(
                        &part.molecule.state,
                        &mut layout,
                    ),
                }
            }
            for (&index, fixed) in &part.fixed {
                let point = layout.get_mut(index).ok_or(Error::Layout)?;
                if native_hypot(point.x - fixed.x, point.y - fixed.y) > 1e-6 {
                    return Err(Error::Fixed.into());
                }
                *point = Point3 {
                    x: fixed.x,
                    y: fixed.y,
                    z: 0.,
                };
            }
            match unfold(&part.molecule, &mut layout, &part.fixed, part.bond_length)? {
                Fold::Clear => {}
                Fold::Crowded => crowded += 1,
                Fold::Stuck => {
                    stuck += 1;
                    continue;
                }
            }
            let mut molecule = part.molecule;
            molecule.set_conformer(wedging::Conformer {
                positions: layout,
                is_3d: false,
            });
            let fischer = crate::fischer::marked_centers(&part.base);
            let drawing = molecular::for_drawing(&molecule, &part.base).map_err(Error::from)?;
            let displays = rewedge(drawing.molecule(), &part.base, &mut work)?;
            let labels = drawing.labels().map_err(Error::from)?;
            cip_warning = cip_warning.or(labels.warning);
            let mut generated = drawing.finish(labels).map_err(Error::from)?;
            for (bond, display) in generated.bonds.iter_mut().zip(displays) {
                bond.display = display;
            }
            if !fischer.is_empty() {
                // Fischer's four plain arms are stereochemical input. Once
                // laid out conventionally, use the same native wedge solver
                // as imported molecules and remove their projection markers.
                let fresh = molecular::for_generated(
                    &molecule,
                    &vec![None; molecule.ids.len()],
                    molecular::DrawingOptions {
                        ring_fusion_hydrogens: false,
                        ..molecular::DrawingOptions::from(&part.base.drawing_style)
                    },
                )
                .map_err(Error::from)?;
                let labels = fresh.labels().map_err(Error::from)?;
                cip_warning = cip_warning.or(labels.warning);
                let fresh = fresh.finish(labels).map_err(Error::from)?;
                let bonds: HashMap<_, _> = fresh
                    .bonds
                    .iter()
                    .map(|bond| (pair(bond.a, bond.b), bond))
                    .collect();
                for bond in &mut generated.bonds {
                    if !fischer.contains(&bond.a) && !fischer.contains(&bond.b) {
                        continue;
                    }
                    let native = bonds.get(&pair(bond.a, bond.b)).ok_or(Error::Layout)?;
                    bond.a = native.a;
                    bond.b = native.b;
                    bond.display.clone_from(&native.display);
                    bond.projection = false;
                }
            }
            let mut merged = part.base.clone();
            let mut raw = positions(&part.base);
            for (((target, generated), p), raw) in merged
                .atoms
                .iter_mut()
                .zip(generated.atoms)
                .zip(&molecule.positions)
                .zip(&mut raw)
            {
                if part.moving.contains(&target.id) {
                    *target = generated;
                    // The original writer multiplies by SCALE; read() then
                    // divides those f64 values before either stereo check.
                    *raw = Point3 {
                        x: (p.x * 28.) / 28.,
                        y: -(-p.y * 28.) / 28.,
                        z: 0.,
                    };
                }
            }
            for (target, generated) in merged.bonds.iter_mut().zip(generated.bonds) {
                if part.moving.contains(&target.a) || part.moving.contains(&target.b) {
                    *target = generated;
                }
            }
            if let Some(warning) = molecular::project_coordination(&mut merged) {
                // A pre-existing ambiguity at one metal must not mask a
                // newly unreadable projection at another in the same ligand.
                if part.base.atoms.iter().any(|atom| {
                    atom.stereo
                        .as_ref()
                        .and_then(|s| s.coordination())
                        .is_some()
                        && molecular::coordination_matches(&part.base, atom.id)
                        && !molecular::coordination_matches(&merged, atom.id)
                }) {
                    return Err(if part.fixed.is_empty() {
                        Error::VisibleChangedWhole
                    } else {
                        Error::VisibleChanged
                    }
                    .into());
                }
                coordination_warning = Some(warning);
            }
            // Installing only half of a new wedge pattern changes the reading.
            if !part.fixed.is_empty()
                && merged.bonds.iter().zip(&part.base.bonds).any(|(b, old)| {
                    !part.moving.contains(&b.a) && !part.moving.contains(&b.b) && b != old
                })
            {
                return Err(Error::VisibleChanged.into());
            }
            let checked = molecular::prepare_at(&merged, &raw).map_err(Error::from)?;
            let mut unspecified = Vec::new();
            for (i, ((old, new), bond)) in molecule
                .state
                .metadata
                .bonds
                .iter()
                .zip(&checked.state.metadata.bonds)
                .zip(&merged.bonds)
                .enumerate()
            {
                if bond.order == 2
                    && old.stereo <= 1
                    && (old.stereo == 1 || new.stereo > 1)
                    && (part.moving.contains(&bond.a) || part.moving.contains(&bond.b))
                {
                    unspecified.push(i);
                }
            }
            for index in unspecified {
                if molecular::depict_unknown_alkene(
                    &molecule,
                    index,
                    &mut merged.bonds,
                    merged.drawing_style.wavy_unknown_alkenes,
                    |bond| part.moving.contains(&bond.a) || part.moving.contains(&bond.b),
                )
                .map_err(Error::from)?
                {
                    wavy += 1;
                } else {
                    crossed += 1;
                }
            }
            if identity(&molecular::prepare_at(&merged, &raw).map_err(Error::from)?)?
                != part.identity
            {
                return Err(if part.fixed.is_empty() {
                    Error::ChemistryChangedWhole
                } else {
                    Error::ChemistryChanged
                }
                .into());
            }
            let mut before = part.base;
            let mut after = merged.clone();
            for atom in &mut before.atoms {
                // Off-axis Fischer objects have no geometric reading;
                // their retained stored configuration remains the input.
                if !fischer.contains(&atom.id) {
                    atom.stereo = None;
                }
            }
            for atom in &mut after.atoms {
                atom.stereo = None;
            }
            for drawing in [&mut before, &mut after] {
                for bond in &mut drawing.bonds {
                    bond.stereo = None;
                    bond.stereo_atoms.clear();
                }
            }
            // Plain Fischer arms visibly encode a tetrahedral reading even
            // after cached atom stereo is stripped for this independent check.
            for cross in crate::fischer::recognize(&before).crosses {
                before.atom_mut(cross.center).ok_or(Error::Layout)?.stereo = Some(cross.reading());
            }
            if identity(&molecular::prepare(&before).map_err(Error::from)?)?
                != identity(&molecular::prepare_at(&after, &raw).map_err(Error::from)?)?
            {
                return Err(if part.fixed.is_empty() {
                    Error::VisibleChangedWhole
                } else {
                    Error::VisibleChanged
                }
                .into());
            }
            for (atom, point) in merged.atoms.into_iter().zip(raw) {
                if part.moving.contains(&atom.id) {
                    let index = *atom_indices.get(&atom.id).ok_or(Error::Layout)?;
                    *result.atoms.get_mut(index).ok_or(Error::Layout)? = atom;
                    *result_positions.get_mut(index).ok_or(Error::Layout)? = point;
                }
            }
            for bond in merged.bonds {
                if part.moving.contains(&bond.a) || part.moving.contains(&bond.b) {
                    let index = *bond_indices
                        .get(&pair(bond.a, bond.b))
                        .ok_or(Error::Layout)?;
                    *result.bonds.get_mut(index).ok_or(Error::Layout)? = bond;
                }
            }
        }
        if let Some(error) = self.deferred_error {
            return Err(error.into());
        }
        result.require_version(reshiki_model::document::EDITOR_BASELINE);
        result.validate().map_err(Error::Document)?;
        if result.atom_labels.steroid_alpha_beta {
            reshiki_model::atom_labels::refresh::refresh_optional_stereo(&mut result);
        }
        let mut warnings = if crossed != 0 {
            vec![format!(
                "{crossed} double bond(s) use a crossed depiction to keep unspecified stereochemistry."
            )]
        } else {
            vec![]
        };
        warnings.extend(cip_warning.map(str::to_owned));
        warnings.extend(coordination_warning.map(str::to_owned));
        if wavy != 0 {
            warnings.push(format!(
                "{wavy} double bond(s) use a wavy substituent bond to keep unspecified stereochemistry."
            ));
        }
        if crowded != 0 {
            warnings.push(format!(
                "Selected atoms in {crowded} molecule(s) now lie close to other atoms. Review the drawing, or choose Selected molecules."
            ));
        }
        if stuck != 0 {
            warnings.push(format!(
                "Selected atoms in {stuck} molecule(s) kept unchanged: cleaned up, they would lie on other atoms. Choose Selected molecules."
            ));
        }
        if self.preserved_attachments != 0 {
            warnings.push(format!(
                "{} attachment-containing structure(s) kept unchanged. Automatic cleanup of multi-center and variable attachments is not yet supported.",
                self.preserved_attachments
            ));
        }
        if self.shown_in_3d != 0 {
            warnings.push(format!(
                "{} molecule(s) shown in 3D kept unchanged.",
                self.shown_in_3d
            ));
        }
        if crate::attachments::present(&result) {
            warnings.push("Attachment targets and charges retained; molecular identifiers and coordination-valence analysis are unavailable for this drawing.".into());
            return Ok(Cleaned {
                document: result,
                molecule: None,
                warnings,
                analysis_policy: AnalysisPolicy::RetainedAttachments,
                analysis_failure: None,
            });
        }
        let analysis_policy = if self.options.scope == Scope::Drawing {
            AnalysisPolicy::Required
        } else {
            AnalysisPolicy::SelectedChemistry
        };
        let (molecule, analysis_failure) = match molecular::prepare_at(&result, &result_positions) {
            Ok(molecule) => (Some(molecule), None),
            Err(error) => {
                if analysis_policy == AnalysisPolicy::Required {
                    return Err(Error::from(error).into());
                }
                let Some(message) = warnings::native_message(&error) else {
                    return Err(Error::from(error).into());
                };
                warnings.push(format!("Selected geometry cleaned. Another part of the drawing needs checking: {message}"));
                (None, Some(error))
            }
        };
        Ok(Cleaned {
            document: result,
            molecule,
            warnings,
            analysis_policy,
            analysis_failure,
        })
    }
}

enum Fold {
    Clear,
    /// Reflected atoms ended closer than half a bond to another atom.
    Crowded,
    /// A moved atom still lies on another atom.
    Stuck,
}

/// Whether each eligible source has an atom that `counts` within `limit`.
fn near(
    layout: &[Point3],
    cell: f64,
    limit: f64,
    from: &dyn Fn(usize) -> bool,
    counts: &dyn Fn(usize, usize) -> bool,
) -> Vec<bool> {
    let key = |point: &Point3| {
        (
            (point.x / cell).floor() as i64,
            (point.y / cell).floor() as i64,
        )
    };
    let mut cells = HashMap::<_, Vec<_>>::new();
    for (index, point) in layout.iter().enumerate() {
        cells.entry(key(point)).or_default().push((index, point));
    }
    layout
        .iter()
        .enumerate()
        .map(|(index, point)| {
            if !from(index) {
                return false;
            }
            let (x, y) = key(point);
            (-1..=1).any(|dx| {
                (-1..=1).any(|dy| {
                    cells
                        .get(&(x.saturating_add(dx), y.saturating_add(dy)))
                        .is_some_and(|others| {
                            others.iter().any(|&(other, q)| {
                                counts(index, other) && (point.x - q.x).hypot(point.y - q.y) < limit
                            })
                        })
                })
            })
        })
        .collect()
}

/// The solver can fold a group of moved atoms onto fixed atoms: it closes a
/// ring on the wrong side of the two fixed atoms that hold it (#1181). Reflect
/// such a group across those two atoms.
fn unfold(
    molecule: &Molecule,
    layout: &mut [Point3],
    fixed: &Coordinates,
    bond_length: f64,
) -> Result<Fold> {
    if fixed.is_empty() {
        return Ok(Fold::Clear);
    }
    let (on, close) = (0.1 * bond_length, 0.5 * bond_length);
    let mut pending: Vec<_> = near(
        layout,
        close,
        on,
        &|index| !fixed.contains_key(&index),
        &|_, other| fixed.contains_key(&other),
    )
    .iter()
    .enumerate()
    .filter_map(|(index, &folded)| folded.then_some(index))
    .collect();
    if pending.is_empty() {
        return Ok(Fold::Clear);
    }
    let mut adjacent = vec![Vec::new(); layout.len()];
    for bond in &molecule.state.graph.bonds {
        adjacent.get_mut(bond.a).ok_or(Error::Layout)?.push(bond.b);
        adjacent.get_mut(bond.b).ok_or(Error::Layout)?.push(bond.a);
    }
    // The reflected group of each atom; atoms that stay share group zero.
    let mut groups = vec![0usize; layout.len()];
    let mut count = 0;
    while let Some(start) = pending.pop() {
        if groups.get(start) != Some(&0) {
            continue;
        }
        count += 1;
        // The moved atoms bonded together, and the fixed atoms that hold them.
        let mut group = vec![start];
        *groups.get_mut(start).ok_or(Error::Layout)? = count;
        let mut holders = Vec::new();
        let mut next = 0;
        while let Some(&index) = group.get(next) {
            next += 1;
            for &other in adjacent.get(index).ok_or(Error::Layout)? {
                if fixed.contains_key(&other) {
                    if !holders.contains(&other) {
                        holders.push(other);
                    }
                } else if groups.get(other) == Some(&0) {
                    *groups.get_mut(other).ok_or(Error::Layout)? = count;
                    group.push(other);
                }
            }
        }
        let &[a, b] = holders.as_slice() else {
            return Ok(Fold::Stuck);
        };
        let (a, b) = (
            fixed.get(&a).ok_or(Error::Layout)?,
            fixed.get(&b).ok_or(Error::Layout)?,
        );
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let length = dx * dx + dy * dy;
        if length == 0. {
            return Ok(Fold::Stuck);
        }
        for &index in &group {
            let point = layout.get_mut(index).ok_or(Error::Layout)?;
            let along = ((point.x - a.x) * dx + (point.y - a.y) * dy) / length;
            point.x = 2. * (a.x + along * dx) - point.x;
            point.y = 2. * (a.y + along * dy) - point.y;
        }
    }
    // A reflected atom must stay clear of every atom outside its own group:
    // the fixed atoms, the moved atoms that stayed and the other groups.
    let reflected = |index: usize| groups.get(index) != Some(&0);
    let outside = |index: usize, other: usize| groups.get(index) != groups.get(other);
    Ok(
        if near(layout, close, on, &reflected, &outside).contains(&true) {
            Fold::Stuck
        } else if near(layout, close, close, &reflected, &outside).contains(&true) {
            Fold::Crowded
        } else {
            Fold::Clear
        },
    )
}

fn rewedge(molecule: &Molecule, base: &Document, work: &mut usize) -> Result<Vec<String>> {
    let state = &molecule.state;
    let axial_ends = state
        .graph
        .bonds
        .iter()
        .zip(&state.metadata.bonds)
        .filter(|(_, metadata)| matches!(metadata.stereo, 6 | 7))
        .flat_map(|(bond, _)| [bond.a, bond.b])
        .collect::<HashSet<_>>();
    let mut wedge = wedging::WedgeState {
        graph: state.graph.clone(),
        metadata: state.metadata.clone(),
        directions: state.directions.clone(),
        rings: state.rings.clone(),
    };
    let properties = wedging::WedgeProperties {
        valences: state.valences.clone(),
        attachment_points: vec![false; molecule.ids.len()],
    };
    let conformer = wedging::Conformer {
        positions: molecule.positions.clone(),
        is_3d: false,
    };
    let indices: HashMap<_, _> = molecule
        .ids
        .iter()
        .enumerate()
        .map(|(i, &id)| (id, i))
        .collect();
    let mut result = Vec::new();
    for (i, bond) in base.bonds.iter().enumerate() {
        let mut display = bond.display.clone();
        let atom = *indices.get(&bond.a).ok_or(Error::Layout)?;
        let axial = axial_ends.contains(&atom)
            && matches!(
                state.directions.get(i),
                Some(Direction::Wedge | Direction::Hash)
            );
        if bond.order == 1
            && !bond.projection
            && matches!(
                display.as_str(),
                "wedge" | "hash" | "hollow_wedge" | "hashed" | "bold"
            )
            && (axial
                || state
                    .metadata
                    .atoms
                    .get(atom)
                    .ok_or(Error::Layout)?
                    .chiral_tag
                    != 0)
        {
            if !axial {
                let storage = state.rings.atoms.iter().try_fold(
                    molecule.ids.len().saturating_add(base.bonds.len()),
                    |size, ring| size.checked_add(ring.len()).ok_or(Error::Limit),
                )?;
                *work = work.checked_sub(storage).ok_or(Error::Limit)?;
                wedge = wedging::wedge_bond(&wedge, &properties, &conformer, i, atom)
                    .map_err(Error::Wedge)?;
            }
            let up = wedge.directions.get(i) == Some(&Direction::Wedge);
            display = match (display.as_str(), up) {
                ("bold", true) => "bold",
                ("bold", false) => "hashed",
                ("hollow_wedge" | "hashed", true) => "hollow_wedge",
                ("hollow_wedge" | "hashed", false) => "hashed",
                (_, true) => "wedge",
                (_, false) => "hash",
            }
            .into();
        }
        result.push(display);
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
