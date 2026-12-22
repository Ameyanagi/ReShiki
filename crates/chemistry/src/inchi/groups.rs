//! InChI's relative/racemic flag applies to the whole stereo layer. It has
//! neither group numbers nor a way to correlate independently sorted components.
use crate::{ranking::StereoGroup, stereo::perception::State};

const SCOPE: &str = "InChI requires one AND or OR group containing every specified tetrahedral centre, with no other atom or axial stereochemistry";
const COMPONENTS: &str = "AND or OR stereo in InChI requires a single connected molecule";
pub const LOST: &str = "InChI cannot preserve every centre and the AND or OR stereo group in this molecule. Use CXSMILES or MOL V3000";

/// Determine whether the whole molecule can use -SRel or -SRac. The kernel
/// can still omit stereo during normalization, so inspect its result too.
pub fn for_state(state: &State) -> Result<Option<&StereoGroup>, &'static str> {
    let meta = &state.metadata;
    if !meta.groups.iter().any(|g| matches!(g.kind, 1 | 2)) {
        return Ok(None);
    }
    let [group] = meta.groups.as_slice() else {
        return Err(SCOPE);
    };
    if group.atoms.is_empty()
        || !group.bonds.is_empty()
        || meta.bonds.iter().any(|b| matches!(b.stereo, 6 | 7))
        || meta.atoms.iter().filter(|a| a.chiral_tag != 0).count() != group.atoms.len()
        || !group.atoms.iter().all(|&i| {
            meta.atoms
                .get(i)
                .is_some_and(|a| matches!(a.chiral_tag, 1 | 2))
        })
    {
        return Err(SCOPE);
    }

    let mut neighbors = vec![Vec::new(); meta.atoms.len()];
    for bond in &state.graph.bonds {
        neighbors.get_mut(bond.a).ok_or(COMPONENTS)?.push(bond.b);
        neighbors.get_mut(bond.b).ok_or(COMPONENTS)?.push(bond.a);
    }
    let mut seen = vec![false; meta.atoms.len()];
    let mut pending = vec![0];
    while let Some(i) = pending.pop() {
        let visited = seen.get_mut(i).ok_or(COMPONENTS)?;
        if !*visited {
            *visited = true;
            pending.extend(neighbors.get(i).ok_or(COMPONENTS)?);
        }
    }
    if seen.contains(&false) {
        return Err(COMPONENTS);
    }
    Ok(Some(group))
}

/// Match ReadInchiLine's segment terminators (ichiread.c). Keep the saved
/// options on the record for CheckINCHI to validate, outside the /s layer.
pub(super) fn record(text: &str) -> &str {
    text.split(['\0', '\r', '\n', '\t'])
        .next()
        .unwrap_or_default()
}

pub(super) fn input_layer(text: &str) -> Result<Option<(u8, usize)>, &'static str> {
    let record = record(text);
    layer(record.split_once('\\').map_or(record, |(id, _)| id).trim())
}

/// Return the group kind and number of specified centres. An isotopic /t
/// layer, if present, restates the full configuration including isotope-only
/// centres. Fixed-H and reconnected layers have their own stereo scopes.
pub(super) fn layer(text: &str) -> Result<Option<(u8, usize)>, &'static str> {
    // The kernel also parses padded or signed /s numbers. Only an explicit
    // /s1 can safely bypass group handling without losing stereo on import.
    if !text
        .split('/')
        .skip(2)
        .any(|part| part.starts_with('s') && part != "s1")
    {
        return Ok(None);
    }
    let mut parts = text.strip_prefix("InChI=1/").ok_or(LOST)?.split('/');
    if parts.next().ok_or(LOST)?.contains('.') {
        return Err(COMPONENTS);
    }
    let mut kind = None;
    let mut count = None;
    let mut isotope = false;
    let mut tetra = false;
    for part in parts {
        match part {
            "s2" | "s3" if kind.is_none() && count.is_some() => {
                kind = Some(if part == "s2" { 1 } else { 2 });
            }
            _ if part.starts_with('i') && !isotope => {
                isotope = true;
                tetra = false;
            }
            _ if part.starts_with('t') && !tetra => {
                let mut n = 0;
                let mut previous = 0;
                for centre in part.strip_prefix('t').ok_or(LOST)?.split(',') {
                    let atom = centre
                        .strip_suffix(['+', '-'])
                        .ok_or(LOST)?
                        .parse::<usize>()
                        .map_err(|_| LOST)?;
                    if atom <= previous {
                        return Err(LOST);
                    }
                    previous = atom;
                    n += 1;
                }
                count = Some(n);
                tetra = true;
            }
            _ if part.starts_with(['s', 'm', 'f', 'r', 't', 'i']) => return Err(LOST),
            _ => {}
        }
    }
    Ok(Some((kind.ok_or(LOST)?, count.ok_or(LOST)?)))
}
