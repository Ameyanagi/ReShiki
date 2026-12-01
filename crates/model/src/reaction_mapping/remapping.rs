//! Propagate a corrected map along the existing pairs in neighboring steps.
use super::{MAX_MAP, compatible, ids, pin_pair};
use crate::{
    document::{Document, MapOrigin},
    reactions::Role,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemapError {
    ReplaceImportedMaps(Vec<u32>),
    Invalid(String),
}
impl std::fmt::Display for RemapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ReplaceImportedMaps(numbers) => write!(
                f,
                "Replace imported {} {}?",
                if numbers.len() == 1 { "map" } else { "maps" },
                numbers
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::Invalid(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for RemapError {}
impl From<String> for RemapError {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}
impl From<&str> for RemapError {
    fn from(message: &str) -> Self {
        Self::Invalid(message.into())
    }
}

pub(super) struct Plan {
    pub doc: Document,
    chains: Vec<Vec<u64>>,
}

pub(super) fn prepare(
    original: &Document,
    arrow: u64,
    left: &[u64],
    right: &[u64],
    pins: &[(u64, u64)],
    confirmed: &[u32],
) -> Result<Plan, RemapError> {
    // Follow actual pairs, not all occurrences of a number in the drawing.
    // Unrelated steps may independently use the same numbers.
    let atoms: HashMap<_, _> = original.atoms.iter().map(|a| (a.id, a)).collect();
    let mut links = HashMap::<u64, Vec<u64>>::new();
    for other in original.reactions.iter().filter(|r| r.arrow != arrow) {
        let [reactants, products] = [Role::Reactant, Role::Product].map(|role| {
            let mut by_number = BTreeMap::<u32, Vec<u64>>::new();
            for id in ids(other, role) {
                if let Some(a) = atoms.get(&id).filter(|a| a.map_num != 0) {
                    by_number.entry(a.map_num).or_default().push(id);
                }
            }
            by_number
        });
        for (number, src) in &reactants {
            if let Some(dst) = products.get(number) {
                // Include duplicate classes without taking their cross product.
                let Some(&first) = src.first() else { continue };
                for &id in src.iter().skip(1).chain(dst) {
                    links.entry(first).or_default().push(id);
                    links.entry(id).or_default().push(first);
                }
            }
        }
    }
    // In an open scheme each chain reaches just one local atom. In a
    // cycle, grow from both sides together: each atom follows its nearest
    // local endpoint (reactant first on a tie). A correction can then
    // change an automatic pair where the fronts meet. Pinned numbers
    // encountered on either side remain constraints on that side.
    let mut chains = Vec::new();
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    for &id in left.iter().chain(right) {
        if visited.insert(id) {
            queue.push_back((id, chains.len()));
            chains.push(vec![id]);
        }
    }
    while let Some((at, index)) = queue.pop_front() {
        for &id in links.get(&at).into_iter().flatten() {
            if visited.insert(id) {
                chains.get_mut(index).ok_or("Missing map chain")?.push(id);
                queue.push_back((id, index));
            }
        }
    }
    let mut hard = HashMap::new();
    for chain in &chains {
        let origin = chain
            .iter()
            .filter_map(|id| atoms.get(id))
            .filter(|a| a.map_num != 0)
            .map(|a| a.map_origin)
            .max()
            .unwrap_or_default();
        let number = chain
            .first()
            .and_then(|&id| original.atom(id))
            .ok_or("Missing reaction atom")?
            .map_num;
        if let Some(&id) = chain.first() {
            hard.insert(id, (number, origin));
        }
    }
    let mut seen = HashSet::new();
    let mut release = BTreeSet::new();
    for &(a, b) in pins {
        if !left.contains(&a) || !right.contains(&b) {
            return Err("Pin one reactant atom to one product atom of this step".into());
        }
        if !compatible(original, a, b) {
            return Err("Pair atoms with the same element and isotope".into());
        }
        if !seen.insert(a) || !seen.insert(b) {
            return Err("Each atom can be pinned to only one partner in this step".into());
        }
        let (na, oa) = *hard.get(&a).ok_or("Missing pinned reactant")?;
        let (nb, ob) = *hard.get(&b).ok_or("Missing pinned product")?;
        for (n, origin, partner, opposite) in [(na, oa, b, right), (nb, ob, a, left)] {
            if !origin.pinned() {
                continue;
            }
            let conflicts = opposite
                .iter()
                .copied()
                .filter(|&id| id != partner)
                .filter_map(|id| hard.get(&id))
                .filter(|(number, lock)| *number == n && lock.pinned());
            for &(_, lock) in conflicts {
                if origin == MapOrigin::User && lock == MapOrigin::User {
                    return Err("This pair conflicts with an existing user pin".into());
                }
                release.insert(n);
            }
        }
        if na != nb && oa.pinned() && ob.pinned() {
            if oa == MapOrigin::User && ob == MapOrigin::User {
                return Err("These atoms have different user-pinned maps".into());
            }
            if oa == MapOrigin::Imported {
                release.insert(na);
            }
            if ob == MapOrigin::Imported {
                release.insert(nb);
            }
        }
    }
    let pending: Vec<_> = release
        .iter()
        .copied()
        .filter(|n| !confirmed.contains(n))
        .collect();
    if !pending.is_empty() {
        return Err(RemapError::ReplaceImportedMaps(pending));
    }
    let mut doc = original.clone();
    for chain in &chains {
        let &(number, origin) = chain
            .first()
            .and_then(|id| hard.get(id))
            .ok_or("Missing chain anchor")?;
        let fixed = origin == MapOrigin::User
            || (origin == MapOrigin::Imported && !release.contains(&number));
        for &id in chain {
            let atom = doc.atom_mut(id).ok_or("Missing chain atom")?;
            if !fixed {
                atom.map_num = 0;
                atom.map_origin = Default::default();
            }
        }
    }
    for &(a, b) in pins {
        pin_pair(
            &mut doc,
            a,
            b,
            original.atom(a).ok_or("Missing pinned atom")?.map_num,
        )?;
    }
    Ok(Plan { doc, chains })
}

impl Plan {
    pub fn propagate(
        &self,
        original: &Document,
        assignments: &mut Vec<(u64, u32)>,
    ) -> Result<Vec<(u64, MapOrigin)>, RemapError> {
        let mut numbers: BTreeMap<_, _> = assignments.iter().copied().collect();
        let mut used: HashSet<_> = self
            .doc
            .atoms
            .iter()
            .map(|a| a.map_num)
            .chain(numbers.values().copied())
            .collect();
        let mut next = 1;
        let mut origins = Vec::new();
        for chain in &self.chains {
            let &first = chain.first().ok_or("Missing chain anchor")?;
            let mut number = numbers
                .get(&first)
                .copied()
                .unwrap_or(self.doc.atom(first).ok_or("Missing chain atom")?.map_num);
            if number == 0 && chain.len() > 1 {
                // An unmatched atom still needs a number for its neighbouring pairs.
                while used.contains(&next) {
                    next += 1;
                }
                if next > MAX_MAP {
                    return Err("No atom map numbers are available".into());
                }
                number = next;
                used.insert(next);
            }
            for &id in chain {
                let previous = original.atom(id).ok_or("Missing chain atom")?;
                let scratch = self.doc.atom(id).ok_or("Missing chain atom")?;
                if number != previous.map_num || (id == first && number != 0) {
                    numbers.insert(id, number);
                }
                let origin = if number == 0 {
                    MapOrigin::Unspecified
                } else if scratch.map_origin.pinned() {
                    scratch.map_origin
                } else {
                    MapOrigin::Automatic
                };
                if origin != previous.map_origin || number != previous.map_num {
                    origins.push((id, origin));
                }
            }
        }
        *assignments = numbers.into_iter().collect();
        Ok(origins)
    }
}
