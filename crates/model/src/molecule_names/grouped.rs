//! Named enantiomeric pairs. Plain canonical identity remains shared with the
//! kernel and deliberately refuses enhanced stereo.
use super::{IdentityRejection, MAX_NAMING_ATOMS, MAX_SMILES_BYTES, chemistry};
use chemistry::{
    smiles::write,
    stereo::perception::{self, State},
};

pub const GROUP_SCOPE: &str = "Naming stereo groups requires one AND or OR group covering every tetrahedral centre, with no unspecified or axial stereochemistry";

/// A racemic or relative prefix denotes both mirror configurations. Keep the
/// group kind, and normalize its number and the choice of representative.
pub fn grouped_identity(state: &State) -> Result<String, String> {
    if state.graph.atoms.is_empty() || state.graph.atoms.len() > MAX_NAMING_ATOMS {
        return Err("Naming supports molecular graphs with 1–512 atoms".into());
    }
    let [group] = state.metadata.groups.as_slice() else {
        return Err(GROUP_SCOPE.into());
    };
    let mut members = group.atoms.clone();
    members.sort_unstable();
    let complete = |s: &State| {
        s.metadata
            .atoms
            .iter()
            .enumerate()
            .filter_map(|(index, a)| (a.chiral_tag != 0).then_some(index))
            .eq(members.iter().copied())
    };
    if !matches!(group.kind, 1 | 2)
        || members.is_empty()
        || !group.bonds.is_empty()
        || !complete(state)
        || state
            .metadata
            .bonds
            .iter()
            .any(|b| b.unknown_stereo || matches!(b.stereo, 1 | 6 | 7))
        || super::unknown_atom_units(state).contains(&true)
    {
        return Err(GROUP_SCOPE.into());
    }
    let mut member = state.clone();
    member.metadata.groups.clear();
    // Preserve the plain identity admission checks, including wildcard atoms,
    // bond orders and nonclassical winding. The name parser also excludes radicals.
    let first = super::canonical_identity(&member).map_err(|reason| match reason {
        IdentityRejection::Write(message) => message,
        _ => "Naming cannot retain this group's atoms, bonds or stereochemistry".into(),
    })?;
    if state
        .graph
        .atoms
        .iter()
        .any(|atom| atom.radical_electrons != 0)
    {
        return Err("Naming stereo groups does not support radical atoms".into());
    }
    let mut member = super::encode_axis_markers(&member).map_err(|_| GROUP_SCOPE)?;
    let mut mirror = member.clone();
    for atom in &mut mirror.metadata.atoms {
        if super::is_tetrahedral(atom.chiral_tag) {
            atom.chiral_tag = 3 - atom.chiral_tag;
        }
        atom.ring_stereo = false;
    }
    // Winding and signed ring memberships must describe the same state.
    // Preserve authoritative E/Z carriers, including those from typed name IR.
    mirror.properties = perception::Properties::unspecified(&mirror.graph);
    let mirror = perception::perceive_bond_configurations(
        &mirror,
        perception::Options {
            clean: true,
            force: true,
            flag_possible: true,
        },
    )?;
    // Drawing preparation can omit possible-centre flags. The mirror has
    // just been perceived with them, so it also catches unmarked centres.
    if !complete(&mirror) || perception::has_unspecified_stereo(&mirror)? {
        return Err(GROUP_SCOPE.into());
    }
    let mut written = write::write(&mirror, Default::default()).map_err(|e| e.to_string())?;
    if first == written.text {
        return Err("A racemic or relative name requires distinct mirror configurations".into());
    }
    if first < written.text {
        written = write::write(&member, Default::default()).map_err(|e| e.to_string())?;
    }
    let mut numbered = group.clone();
    numbered.write_id = 1;
    member.metadata.groups.push(numbered);
    let suffix =
        write::cx_groups(&member.metadata, &written.atom_order).map_err(|e| e.to_string())?;
    if written.text.len() + suffix.len() > MAX_SMILES_BYTES {
        return Err("The grouped naming identity exceeds the SMILES length limit".into());
    }
    Ok(written.text + &suffix)
}
