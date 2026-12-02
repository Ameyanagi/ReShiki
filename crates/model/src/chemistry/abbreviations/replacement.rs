//! Replace a selected endpoint using the catalog template geometry, which is
//! ReShiki's own depiction of the group SMILES. Chemistry preparation and
//! drawing reconstruction remain Rust calculations; the final whole-document
//! check and full CIP labels are the caller's responsibility.
use super::{
    AttachmentPolicy, Preset, Spelling, check_size, lookup, lookup_bundled, validate_with_policy,
};
#[cfg(all(target_os = "windows", target_arch = "aarch64"))]
use crate::chemistry::windows_trigonometry as trigonometry;
use crate::{
    abbreviations::Abbreviation,
    chemistry::{
        RDKIT_VERSION,
        document::{self, BondLabel, Labels, Molecule},
        graph::Graph,
        kekulize::Direction,
        ranking::Metadata,
        sanitize, smiles,
        stereo::{Point3, perception},
    },
    document::Document,
};

use std::collections::{HashMap, HashSet};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Choose a defined abbreviation")]
    Label,
    #[error(
        "Residues have two attachment points; draw the residue explicitly and use Find or Contract"
    )]
    Residue,
    #[error("Select one terminal atom or one abbreviation to replace")]
    Selection,
    #[error("Select an endpoint with a single bond, or an isolated atom")]
    Attachment,
    #[error("The attachment bond has invalid geometry")]
    Geometry,
    #[error("Object ID limit exceeded")]
    Identity,
    #[error("Invalid abbreviation definition: {0}")]
    Definition(String),
    #[error(transparent)]
    Abbreviation(#[from] super::Error),
    #[error(transparent)]
    Smiles(#[from] smiles::Error),
    #[error(transparent)]
    Sanitization(#[from] sanitize::Error),
    #[error(transparent)]
    Drawing(#[from] document::Error),
}
type Result<T> = std::result::Result<T, Error>;
fn at<T>(items: &[T], index: usize) -> Result<&T> {
    items
        .get(index)
        .ok_or_else(|| Error::Definition("Missing template item".into()))
}

/// Two-coordinate specialization of CPython's compensated vector_norm. Inputs
/// are differences of drawing f32 coordinates, so finite nonzero magnitudes are
/// normal f64 values and the power-of-two scale cannot overflow or underflow.
/// See CPython Modules/mathmodule.c (PSF license); this preserves math.hypot's
/// rounding at attachment lengths that put generated positions at f32 midpoints.
fn native_hypot(x: f64, y: f64) -> f64 {
    let maximum = x.abs().max(y.abs());
    if !maximum.is_finite() || maximum == 0.0 || x.is_nan() || y.is_nan() {
        return maximum;
    }
    let exponent = ((maximum.to_bits() >> 52) & 0x7ff) as i32;
    let scale = 2.0_f64.powi(1022 - exponent);
    let mut sum = 1.0;
    let mut products = 0.0;
    let mut additions = 0.0;
    for value in [x.abs(), y.abs()] {
        let value = value * scale;
        let square = value * value;
        let error = value.mul_add(value, -square);
        let combined = sum + square;
        additions += square - (combined - sum);
        products += error;
        sum = combined;
    }
    let mut norm = (sum - 1.0 + (products + additions)).sqrt();
    let square = -norm * norm;
    let error = (-norm).mul_add(norm, -square);
    let combined = sum + square;
    additions += square - (combined - sum);
    products += error;
    sum = combined;
    norm += (sum - 1.0 + (products + additions)) / (2.0 * norm);
    norm / scale
}

/// Restore the fixed fragment's chemistry after deleting its outside dummy.
/// No template contains stereo tags, so its full CIP result is provably empty;
/// this condition is checked before supplying empty labels to reconstruction.
/// Also returns whether the attachment atom received a temporary hydrogen.
fn fragment(preset: &Preset) -> Result<(perception::State, bool)> {
    let prepared = smiles::prepare(&preset.smiles)?;
    if !prepared.state.metadata.groups.is_empty() {
        return Err(Error::Definition(
            "Enhanced stereo groups cannot be retained in abbreviation templates".into(),
        ));
    }
    if at(&prepared.state.graph.atoms, 0)?.atomic_number != 0
        || prepared
            .state
            .metadata
            .atoms
            .iter()
            .any(|a| a.chiral_tag != 0 || a.map_present)
        || prepared
            .state
            .metadata
            .bonds
            .iter()
            .any(|b| b.stereo != 0 || !b.stereo_atoms.is_empty())
        || prepared
            .state
            .properties
            .atoms
            .iter()
            .any(|a| a.cip_code.is_some())
        || prepared
            .state
            .properties
            .bond_codes
            .iter()
            .any(Option::is_some)
    {
        return Err(Error::Definition(
            "Template contains unexpected stereo or map annotations".into(),
        ));
    }
    let graph = prepared.state.graph;
    let mut atoms = graph.atoms.into_iter().skip(1).collect::<Vec<_>>();
    let root = atoms
        .first_mut()
        .ok_or_else(|| Error::Definition("Missing attachment atom".into()))?;
    root.no_implicit = false;
    root.radical_electrons = 0;
    // An aromatic N-linked azole (pyrrol-1-yl, imidazol-1-yl...) needs its
    // hydrogen written while it stands alone, or the ring cannot kekulize.
    // build_replacement_part removes it again once the bond is restored.
    let added_hydrogen = root.aromatic && root.atomic_number != 6;
    if added_hydrogen {
        root.explicit_hydrogens += 1;
    }
    let bonds = graph
        .bonds
        .into_iter()
        .filter(|b| b.a != 0 && b.b != 0)
        .map(|mut b| {
            b.a -= 1;
            b.b -= 1;
            b
        })
        .collect();
    let graph = Graph { atoms, bonds };
    let sanitized = sanitize::sanitize(
        &graph,
        &Metadata::unspecified(&graph),
        &vec![Direction::None; graph.bonds.len()],
    )?;
    let properties = perception::Properties::unspecified(&sanitized.graph);
    let state = perception::State {
        graph: sanitized.graph,
        metadata: sanitized.metadata,
        directions: sanitized.directions,
        conformer: None,
        valences: sanitized.valences,
        conjugated: sanitized.conjugated,
        hybridizations: sanitized.hybridizations,
        rings: perception::RingCache {
            kind: perception::RingKind::Symmetric,
            atoms: sanitized.rings,
        },
        properties,
    };
    Ok((state, added_hydrogen))
}

/// Mirror the original replacement edit. It retains the existing attachment ID,
/// appends new atoms/bonds, extends groups/reaction membership and replaces only
/// intersecting abbreviations. Input and final whole-document chemistry should
/// be prepared by the caller, just as they are around the original Python edit.
pub fn replace(document: &Document, selection: &[u64], label: &str) -> Result<Document> {
    replace_with_policy(document, selection, label, AttachmentPolicy::Terminal)
}

pub fn replace_with_policy(
    document: &Document,
    selection: &[u64],
    label: &str,
    policy: AttachmentPolicy,
) -> Result<Document> {
    if super::residue(label).is_some() {
        return Err(Error::Residue);
    }
    if crate::common_groups::LABELS.contains(&label) {
        return crate::common_groups::replace_with_policy(document, selection, label, policy);
    }
    let found = lookup(label)?.ok_or(Error::Label)?;
    replace_preset(document, selection, label, found, policy)
}

/// Replace with the bundled definition even when the user's catalog
/// overrides that label. Fixed spellings (OCH3 as OMe) and groups built from
/// another group (MgBr from Et) must keep their own chemistry.
pub fn replace_bundled(document: &Document, selection: &[u64], label: &str) -> Result<Document> {
    replace_bundled_with_policy(document, selection, label, AttachmentPolicy::Terminal)
}

pub fn replace_bundled_with_policy(
    document: &Document,
    selection: &[u64],
    label: &str,
    policy: AttachmentPolicy,
) -> Result<Document> {
    if super::residue(label).is_some() {
        return Err(Error::Residue);
    }
    if crate::common_groups::LABELS.contains(&label) {
        return crate::common_groups::replace_with_policy(document, selection, label, policy);
    }
    let found = lookup_bundled(label)?.ok_or(Error::Label)?;
    replace_preset(document, selection, label, found, policy)
}

fn replace_preset(
    document: &Document,
    selection: &[u64],
    label: &str,
    (preset, spelling): (std::sync::Arc<Preset>, Spelling),
    policy: AttachmentPolicy,
) -> Result<Document> {
    check_size(document)?;
    if selection.len() > 100_000 {
        return Err(Error::Selection);
    }
    let remove: HashSet<_> = selection.iter().copied().collect();
    if document
        .atoms
        .iter()
        .any(|atom| remove.contains(&atom.id) && atom.stereo_group.is_some())
    {
        return Err(Error::Definition(
            "Replacing these atoms would remove enhanced stereo group membership".into(),
        ));
    }
    let old = document
        .abbreviations
        .iter()
        .find(|g| g.members.iter().copied().collect::<HashSet<_>>() == remove);
    let target = old
        .map(|g| g.anchor)
        .or_else(|| {
            if selection.len() == 1 {
                selection.first().copied()
            } else {
                None
            }
        })
        .ok_or(Error::Selection)?;
    let atoms: HashMap<_, _> = document.atoms.iter().map(|a| (a.id, a)).collect();
    let anchor = atoms.get(&target).ok_or(Error::Selection)?;
    let highlight = crate::highlights::atom_color(document, anchor);
    let boundary = document
        .bonds
        .iter()
        .filter(|b| remove.contains(&b.a) != remove.contains(&b.b))
        .collect::<Vec<_>>();
    if boundary.len() > 1
        || boundary
            .iter()
            .any(|b| b.order != 1 || b.a != target && b.b != target)
    {
        return Err(Error::Attachment);
    }
    let geometry = preset.positions()?;
    let root = at(geometry, 1)?;
    let dummy = at(geometry, 0)?;
    let original_angle = (-(dummy.y - root.y)).atan2(dummy.x - root.x);
    // Requests pass through serde_json::Value before encoding, which promotes
    // the exact f32 value to f64 before the worker receives its coordinates.
    let origin = Point3 {
        x: f64::from(anchor.position.x),
        y: f64::from(anchor.position.y),
        z: 0.0,
    };
    let outside = boundary
        .first()
        .map(|b| {
            atoms
                .get(&if b.a == target { b.b } else { b.a })
                .map(|a| Point3 {
                    x: f64::from(a.position.x),
                    y: f64::from(a.position.y),
                    z: 0.0,
                })
                .ok_or(Error::Attachment)
        })
        .transpose()?;
    let desired_angle = outside
        .map(|p| (p.y - origin.y).atan2(p.x - origin.x))
        .unwrap_or(std::f64::consts::PI);
    let angle = desired_angle - original_angle;
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    let (s, c) = trigonometry::sin_cos(angle).ok_or(Error::Geometry)?;
    #[cfg(not(all(target_os = "windows", target_arch = "aarch64")))]
    let (c, s) = (angle.cos(), angle.sin());
    let scale = outside
        .map(|p| native_hypot(p.x - origin.x, p.y - origin.y) / 1.5)
        .unwrap_or(28.0);
    if !scale.is_finite() || scale < 0.1 {
        return Err(Error::Geometry);
    }
    let (ids, positions) =
        place_replacement_atoms(document, geometry, target, root, &origin, scale, (c, s))?;
    let part = build_replacement_part(&preset, ids, positions, target, anchor)?;
    let (mut result, members) = splice_replacement(document, part, &remove, target);
    result.abbreviations.push(Abbreviation {
        label_style: old.and_then(|g| g.label_style.clone()),
        label_color_override: old.is_some_and(|g| g.label_color_override),
        highlight,
        highlight_style: highlight.and(crate::highlights::atom_style_override(document, anchor)),
        alignment: Default::default(),
        // An alias keeps the typed spelling; its reverse is not defined.
        // A typed reverse spelling (MeO) is the group under its label (OMe).
        label: match spelling {
            Spelling::Reverse => preset.label.clone(),
            Spelling::Label | Spelling::Alias => label.into(),
        },
        reverse_label: match spelling {
            Spelling::Alias => String::new(),
            Spelling::Label | Spelling::Reverse => preset.reverse_label.clone(),
        },
        anchor: target,
        exit: None,
        members,
    });
    if let Some(color) = highlight {
        crate::highlights::apply(&mut result, &[target], Some(color));
    }
    result.require_version(crate::document::EDITOR_BASELINE);
    crate::ring_fills::prune(&mut result);
    validate_with_policy(&result, policy)?;
    Ok(result)
}

fn place_replacement_atoms(
    document: &Document,
    geometry: &[Point3],
    target: u64,
    root: &Point3,
    origin: &Point3,
    scale: f64,
    rotation: (f64, f64),
) -> Result<(Vec<u64>, Vec<Point3>)> {
    let (c, s) = rotation;
    // The reference includes group IDs but excludes reaction references.
    let maximum = document
        .atoms
        .iter()
        .map(|a| a.id)
        .chain(document.annotations.iter().map(|a| a.id))
        .chain(document.arrows.iter().map(|a| a.id))
        .chain(document.graphics.iter().map(|a| a.id))
        .chain(document.groups.iter().map(|a| a.id))
        .max()
        .unwrap_or(0);
    let mut next_id = u128::from(maximum) + 1;
    let mut ids = Vec::with_capacity(geometry.len() - 1);
    let mut positions = Vec::with_capacity(geometry.len() - 1);
    for (index, point) in geometry.iter().enumerate().skip(1) {
        let identifier = if index == 1 {
            u128::from(target)
        } else {
            let id = next_id;
            next_id += 1;
            id
        };
        if identifier >= u128::from(u64::MAX) {
            return Err(Error::Identity);
        }
        ids.push(u64::try_from(identifier).map_err(|_| Error::Identity)?);
        let x = (point.x - root.x) * scale;
        let y = -(point.y - root.y) * scale;
        positions.push(Point3 {
            x: (origin.x + x * c - y * s) / 28.0,
            y: -(origin.y + x * s + y * c) / 28.0,
            z: 0.0,
        });
    }
    Ok((ids, positions))
}

fn build_replacement_part(
    preset: &Preset,
    ids: Vec<u64>,
    positions: Vec<Point3>,
    target: u64,
    anchor: &crate::document::Atom,
) -> Result<Document> {
    let (state, added_hydrogen) = fragment(preset)?;
    let mut molecule = Molecule {
        rdkit_version: RDKIT_VERSION,
        ids,
        positions,
        state,
    };
    molecule.set_conformer(crate::chemistry::stereo::wedging::Conformer {
        positions: molecule.positions.clone(),
        is_3d: false,
    });
    let drawing = document::for_import(&molecule, false, &vec![None; molecule.ids.len()])?;
    let state = &drawing.molecule().state;
    if state.metadata.atoms.iter().any(|a| a.chiral_tag != 0)
        || state
            .metadata
            .bonds
            .iter()
            .any(|b| b.stereo != 0 || !b.stereo_atoms.is_empty())
    {
        return Err(Error::Definition(
            "Reconstructed template contains unexpected stereo".into(),
        ));
    }
    let labels = Labels {
        warning: None,
        rdkit_version: RDKIT_VERSION.into(),
        atoms: vec![None; molecule.ids.len()],
        bonds: state
            .graph
            .bonds
            .iter()
            .map(|_| BondLabel {
                code: None,
                stereo: 0,
                stereo_atoms: Vec::new(),
            })
            .collect(),
    };
    // Responses also pass through Value: JSON first recovers each f64, then
    // Document rounds it to f32 exactly as the shared drawing builder does.
    let mut part = drawing.finish(labels)?;
    for atom in &mut part.atoms {
        if atom.id == target {
            atom.text_style = anchor.text_style.clone();
            atom.display.highlight = anchor.display.highlight;
            atom.display.highlight_style = anchor.display.highlight_style;
            // Reconstruction may kekulize the root, so track the hydrogen
            // itself rather than the aromatic flag.
            if added_hydrogen {
                atom.explicit_h = atom.explicit_h.saturating_sub(1);
            }
        }
    }
    Ok(part)
}

fn splice_replacement(
    document: &Document,
    part: Document,
    remove: &HashSet<u64>,
    target: u64,
) -> (Document, Vec<u64>) {
    let members = part.atoms.iter().map(|a| a.id).collect::<Vec<_>>();
    let mut result = document.clone();
    result.atoms.retain(|a| !remove.contains(&a.id));
    result.atoms.extend(part.atoms);
    result
        .bonds
        .retain(|b| !(remove.contains(&b.a) && remove.contains(&b.b)));
    result.bonds.extend(part.bonds);
    for group in &mut result.groups {
        if group.members.contains(&target) {
            group.members.retain(|id| !remove.contains(id));
            group.members.extend(&members);
        }
    }
    result
        .abbreviations
        .retain(|g| !g.members.iter().any(|id| remove.contains(id)));
    for reaction in &mut result.reactions {
        for role in [
            &mut reaction.reactants,
            &mut reaction.products,
            &mut reaction.agents,
        ] {
            for participant in role {
                if participant.atoms.contains(&target) {
                    participant.atoms.retain(|id| !remove.contains(id));
                    participant.atoms.extend(&members);
                }
            }
        }
    }
    (result, members)
}

#[cfg(test)]
mod tests;
