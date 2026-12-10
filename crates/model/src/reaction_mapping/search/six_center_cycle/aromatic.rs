//! Valence-preserving Kekulé forms of the aromatic systems involved in a map.
use super::{Atom, BondClass, Graph, Score, alternating, edge, eligible_sigma_edits};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

type Pair = (usize, usize);
type Orders = BTreeMap<Pair, u8>;
type Map = HashMap<usize, usize>;

const MAX_SYSTEM_FORMS: usize = 32;
const MAX_MATCHING_STATES: usize = 4096;
const MAX_FORM_PAIRS: usize = 128;

#[derive(Debug)]
pub(in super::super) struct System {
    atoms: Vec<usize>,
    forms: Option<Vec<Orders>>,
}
impl System {
    pub(super) fn double_count(&self) -> Option<u32> {
        Some(
            self.forms
                .as_ref()?
                .first()?
                .values()
                .filter(|&&o| o == 2)
                .count() as u32,
        )
    }
}

/// Keep the double-bond incidence at each atom from the chemistry kernel's
/// Kekulé assignment. Enumerating perfect matchings on just the atoms needing
/// a double retains fused-junction valences and heteroatom lone pairs.
pub(in super::super) fn systems(
    atoms: &[Atom],
    edges: &BTreeMap<Pair, BondClass>,
    canonical: Option<&Orders>,
) -> Vec<System> {
    let mut neighbors = BTreeMap::<usize, Vec<usize>>::new();
    for (&(a, b), bond) in edges {
        if bond.order == 4 {
            neighbors.entry(a).or_default().push(b);
            neighbors.entry(b).or_default().push(a);
        }
    }
    let mut seen = HashSet::new();
    let mut systems = Vec::new();
    for &start in neighbors.keys() {
        if !seen.insert(start) {
            continue;
        }
        let mut members = vec![start];
        let mut bonds = Orders::new();
        let mut pos = 0;
        while let Some(&at) = members.get(pos) {
            for &next in neighbors.get(&at).into_iter().flatten() {
                bonds.insert(edge(at, next), 1);
                if seen.insert(next) {
                    members.push(next);
                }
            }
            pos += 1;
        }
        let forms = canonical.and_then(|known| {
            if !members.iter().all(|&i| {
                atoms.get(i).is_some_and(|a| {
                    matches!(a.element.as_str(), "C" | "N" | "O" | "S")
                        && a.charge == 0
                        && a.radical == 0
                })
            }) {
                return None;
            }
            let mut need = BTreeSet::new();
            for &(a, b) in bonds.keys() {
                match known.get(&(a, b))? {
                    1 => (),
                    2 if need.insert(a) && need.insert(b) => (),
                    _ => return None,
                }
            }
            let mut out = Vec::new();
            let mut states = MAX_MATCHING_STATES;
            enumerate(&neighbors, &mut need, &mut bonds, &mut out, &mut states)?;
            Some(out)
        });
        systems.push(System {
            atoms: members,
            forms,
        });
    }
    systems
}

fn enumerate(
    neighbors: &BTreeMap<usize, Vec<usize>>,
    need: &mut BTreeSet<usize>,
    bonds: &mut Orders,
    out: &mut Vec<Orders>,
    states: &mut usize,
) -> Option<()> {
    *states = states.checked_sub(1)?;
    let Some(a) = need.pop_first() else {
        if out.len() == MAX_SYSTEM_FORMS {
            return None;
        }
        out.push(bonds.clone());
        return Some(());
    };
    for &b in neighbors.get(&a)? {
        if need.remove(&b) {
            let pair = edge(a, b);
            bonds.insert(pair, 2);
            enumerate(neighbors, need, bonds, out, states)?;
            bonds.insert(pair, 1);
            need.insert(b);
        }
    }
    need.insert(a);
    Some(())
}

#[derive(Clone, Copy)]
struct HydrogenTransfer {
    ipso: usize,
    ortho: usize,
    heteroatom: usize,
    drawn_h: Option<usize>,
}
#[derive(Clone, Copy)]
pub(super) struct Form<'a> {
    orders: Option<&'a Orders>,
    transfer: Option<HydrogenTransfer>,
}
impl Form<'_> {
    pub(super) const PLAIN: Self = Self {
        orders: None,
        transfer: None,
    };
    fn before_rearomatization(self, transfer: Option<HydrogenTransfer>) -> Option<Self> {
        let site = transfer?;
        (self.orders?.get(&edge(site.ipso, site.ortho)) == Some(&2))
            .then_some(Self { transfer, ..self })
    }

    pub(super) fn order(self, e: Pair, bond: Option<&BondClass>) -> u8 {
        if let Some(site) = self.transfer {
            if e == edge(site.ipso, site.ortho) {
                return 1;
            }
            if e == edge(site.ipso, site.heteroatom) {
                return 2;
            }
            if let Some(h) = site.drawn_h {
                if e == edge(site.heteroatom, h) {
                    return 0;
                }
                if e == edge(site.ortho, h) {
                    return 1;
                }
            }
        }
        self.orders
            .and_then(|o| o.get(&e))
            .copied()
            .unwrap_or_else(|| bond.map_or(0, |b| b.order))
    }
    pub(super) fn hydrogens(self, id: usize, atom: &Atom) -> i64 {
        let h = i64::from(atom.undrawn_h);
        match self.transfer.filter(|site| site.drawn_h.is_none()) {
            Some(site) if site.heteroatom == id => h - 1,
            Some(site) if site.ortho == id => h + 1,
            _ => h,
        }
    }
}

/// Include both ends of every edit, including an end that is aromatic only
/// on the opposite side. Grow across shared atoms until entire overlapping
/// systems are present on both sides (a fused ring can partly dearomatize).
fn affected<'a>(
    source: &'a Graph,
    target: &'a Graph,
    map: &Map,
    inverse: &Map,
) -> [Vec<&'a System>; 2] {
    let edits = |g: &Graph, other: &Graph, m: &Map| -> HashSet<usize> {
        g.edges
            .iter()
            .filter(|&(&(a, b), bond)| {
                m.get(&a)
                    .zip(m.get(&b))
                    .and_then(|(&x, &y)| other.edges.get(&edge(x, y)))
                    .is_none_or(|new| {
                        new.order != bond.order
                            || new.donor != bond.donor.and_then(|d| m.get(&d).copied())
                    })
            })
            .flat_map(|(&(a, b), _)| [a, b])
            .chain(m.iter().filter_map(|(&a, &b)| {
                (g.atoms.get(a)?.undrawn_h != other.atoms.get(b)?.undrawn_h).then_some(a)
            }))
            .collect()
    };
    let mut left = edits(source, target, map);
    let mut right = edits(target, source, inverse);
    loop {
        let n = left.len() + right.len();
        left.extend(right.iter().filter_map(|b| inverse.get(b)));
        right.extend(left.iter().filter_map(|a| map.get(a)));
        for (g, touched) in [(source, &mut left), (target, &mut right)] {
            for system in &g.aromatic {
                if system.atoms.iter().any(|a| touched.contains(a)) {
                    touched.extend(&system.atoms);
                }
            }
        }
        if left.len() + right.len() == n {
            break;
        }
    }
    [(source, left), (target, right)].map(|(g, touched)| {
        g.aromatic
            .iter()
            .filter(|s| s.atoms.iter().any(|a| touched.contains(a)))
            .collect()
    })
}

fn combinations(sides: &[Vec<&System>; 2]) -> Option<usize> {
    sides.iter().flatten().try_fold(1_usize, |n, s| {
        n.checked_mul(s.forms.as_ref()?.len())
            .filter(|&n| n > 0 && n <= MAX_FORM_PAIRS)
    })
}

pub(in super::super) fn needs_review(
    source: &Graph,
    target: &Graph,
    map: &Map,
    score: &Score,
) -> bool {
    if source.aromatic.is_empty() && target.aromatic.is_empty() {
        return false;
    }
    let Some(sigma) = eligible_sigma_edits(source, target, map, score) else {
        return false;
    };
    let inverse = map.iter().map(|(&a, &b)| (b, a)).collect();
    let sides = affected(source, target, map, &inverse);
    if combinations(&sides).is_none() {
        return true;
    }
    if score.six_center_cycle {
        return false;
    }
    // Some adjacent positions in a heteroarene (e.g. the two beta carbons
    // of thiophene) are single in every neutral Kekulé form. Reversing
    // rearomatization there would require a charge-separated form.
    let unavailable = |site: Option<HydrogenTransfer>, systems: &[&System]| {
        site.is_some_and(|site| {
            !systems
                .iter()
                .flat_map(|s| s.forms.iter().flatten())
                .any(|form| form.get(&edge(site.ipso, site.ortho)) == Some(&2))
        })
    };
    unavailable(
        rearomatization(source, target, map, sigma, score.property_delta),
        &sides[1],
    ) || unavailable(
        rearomatization(target, source, &inverse, sigma, score.property_delta),
        &sides[0],
    )
}

fn forms<'a>(systems: &[&'a System]) -> Cow<'a, [Orders]> {
    if let [system] = systems {
        return Cow::Borrowed(system.forms.as_deref().unwrap_or_default());
    }
    let mut result = vec![Orders::new()];
    for system in systems {
        let mut next = Vec::new();
        for form in system.forms.iter().flatten() {
            for current in &result {
                let mut combined = current.clone();
                combined.extend(form);
                next.push(combined);
            }
        }
        result = next;
    }
    Cow::Owned(result)
}

/// Rearomatization transfers H from the newly substituted ortho position to
/// an exocyclic OH, SH, NH₂ or NHR. Reverse it only on a Kekulé form with
/// an ipso–ortho double bond. A direct dienone or pyridone needs no H transfer.
fn rearomatization(
    source: &Graph,
    target: &Graph,
    map: &Map,
    sigma: usize,
    delta: u64,
) -> Option<HydrogenTransfer> {
    // A drawn transfer also breaks a C–H bond and forms a heteroatom–H bond.
    let drawn = match (sigma, delta) {
        (2, 2) => false,
        (4, 2) => true,
        _ => return None,
    };
    let (mut donor, mut acceptor) = (None, None);
    for (&a, &b) in map {
        let (x, y) = (source.atoms.get(a)?, target.atoms.get(b)?);
        let (old_h, new_h) = if drawn {
            if x.undrawn_h != y.undrawn_h {
                return None;
            }
            (x.h, y.h)
        } else {
            (x.undrawn_h, y.undrawn_h)
        };
        match i64::from(new_h) - i64::from(old_h) {
            0 => (),
            1 if acceptor.is_none() && y.radical == 0 && y.charge == 0 => acceptor = Some((a, b)),
            -1 if donor.is_none() => donor = Some((a, b)),
            _ => return None,
        }
    }
    let (old_heteroatom, heteroatom) = acceptor?;
    let (old_c, ortho) = donor?;
    let drawn_h = if drawn {
        let (_, &h) = map.iter().find(|&(&a, &b)| {
            source
                .atoms
                .get(a)
                .is_some_and(|h| h.element == "H" && h.charge == 0 && h.radical == 0)
                && source
                    .edges
                    .get(&edge(old_c, a))
                    .is_some_and(|e| e.order == 1)
                && target
                    .edges
                    .get(&edge(heteroatom, b))
                    .is_some_and(|e| e.order == 1)
                && source.degree(a) == 1
                && target.degree(b) == 1
        })?;
        Some(h)
    } else {
        None
    };
    let atom = target.atoms.get(heteroatom)?;
    let degree = match (atom.element.as_str(), atom.undrawn_h + u32::from(drawn)) {
        ("O" | "S", 1) | ("N", 2) => 1,
        ("N", 1) => 2,
        _ => return None,
    };
    if source.degree(old_heteroatom) != degree + 1
        || target.degree(heteroatom) != degree + usize::from(drawn)
        || target.degree(ortho) + usize::from(drawn) != source.degree(old_c) + 1
    {
        return None;
    }
    let mut sites = map.iter().filter(|&(&a, &b)| {
        source
            .edges
            .get(&edge(a, old_heteroatom))
            .is_some_and(|e| e.order == 1)
            && target
                .edges
                .get(&edge(b, heteroatom))
                .is_some_and(|e| e.order == 1)
            && source
                .edges
                .get(&edge(a, old_c))
                .is_some_and(|e| e.order == 4)
            && target
                .edges
                .get(&edge(b, ortho))
                .is_some_and(|e| e.order == 4)
    });
    let (_, &ipso) = sites.next()?;
    // An NHR group has a second neighbour. The retained ipso attachment
    // must still identify a unique site for the reverse hydrogen transfer.
    if sites.next().is_some() {
        return None;
    }
    Some(HydrogenTransfer {
        ipso,
        ortho,
        heteroatom,
        drawn_h,
    })
}

pub(super) fn matches(
    source: &Graph,
    target: &Graph,
    map: &Map,
    inverse: &Map,
    sigma: usize,
    delta: u64,
    extra_work: &mut u64,
) -> bool {
    if source.aromatic.is_empty() && target.aromatic.is_empty() {
        return false;
    }
    let sides = affected(source, target, map, inverse);
    if sides.iter().all(Vec::is_empty) || combinations(&sides).is_none() {
        return false;
    }
    let (left_transfer, right_transfer) = (
        rearomatization(target, source, inverse, sigma, delta),
        rearomatization(source, target, map, sigma, delta),
    );
    let [left, right] = sides.map(|systems| forms(&systems));
    let pass_cost = (source.edges.len() + target.edges.len() + map.len()) as u64;
    let mut test = |lf, rf| {
        *extra_work += pass_cost;
        alternating(source, target, map, inverse, lf, rf)
    };
    for l in left.iter() {
        let lf = Form {
            orders: Some(l),
            transfer: None,
        };
        for r in right.iter() {
            let rf = Form {
                orders: Some(r),
                transfer: None,
            };
            if test(lf, rf)
                || lf
                    .before_rearomatization(left_transfer)
                    .is_some_and(|transfer| test(transfer, rf))
                || rf
                    .before_rearomatization(right_transfer)
                    .is_some_and(|transfer| test(lf, transfer))
            {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assignment_cap_requires_review_only_if_the_component_is_edited() {
        // A 2 × 8 ladder has 34 perfect matchings, two more than the cap.
        let width = 8;
        let mut edges = BTreeMap::new();
        let mut canonical = Orders::new();
        for i in 0..width {
            let mut bonds = vec![((i, i + width), 2)];
            if i + 1 < width {
                bonds.extend([((i, i + 1), 1), ((i + width, i + width + 1), 1)]);
            }
            for (e, order) in bonds {
                edges.insert(
                    e,
                    BondClass {
                        order: 4,
                        donor: None,
                        ring: false,
                    },
                );
                canonical.insert(e, order);
            }
        }
        let oxygen = width * 2;
        let (alpha, beta, gamma) = (oxygen + 1, oxygen + 2, oxygen + 3);
        let graph = |rearranged: bool| {
            let mut atoms: Vec<_> = (0..=gamma)
                .map(|i| Atom {
                    id: i as u64,
                    element: "C".into(),
                    isotope: 0,
                    map: 0,
                    charge: 0,
                    h: 0,
                    undrawn_h: 0,
                    radical: 0,
                })
                .collect();
            atoms[oxygen].element = "O".into();
            // Attach an allyl ether to one end of the ladder. In the product
            // its gamma carbon bonds to the adjacent carbon, which loses H.
            for (atom, h) in [
                (width, u32::from(!rearranged)),
                (oxygen, u32::from(rearranged)),
                (alpha, 2),
                (beta, 1),
                (gamma, 2),
            ] {
                atoms[atom].h = h;
                atoms[atom].undrawn_h = h;
            }
            let mut edges = edges.clone();
            let (a, b) = if rearranged {
                (width, gamma)
            } else {
                (oxygen, alpha)
            };
            for (a, b, order) in [
                (a, b, 1),
                (0, oxygen, 1),
                (alpha, beta, if rearranged { 2 } else { 1 }),
                (beta, gamma, if rearranged { 1 } else { 2 }),
            ] {
                edges.insert(
                    edge(a, b),
                    BondClass {
                        order,
                        donor: None,
                        ring: false,
                    },
                );
            }
            let aromatic = systems(&atoms, &edges, Some(&canonical));
            Graph {
                atoms,
                edges,
                aromatic,
                strict: false,
            }
        };
        let left = graph(false);
        assert!(left.aromatic[0].forms.is_none());
        let identity: Map = (0..=gamma).map(|i| (i, i)).collect();
        let review = |right: &Graph| {
            let score = super::super::super::score(&left, right, &identity, false, &mut 0);
            needs_review(&left, right, &identity, &score)
        };
        assert!(!review(&left));
        let mut right = graph(true);
        assert!(review(&right));
        right.atoms[beta].radical = 1;
        assert!(!review(&right));
    }
}
