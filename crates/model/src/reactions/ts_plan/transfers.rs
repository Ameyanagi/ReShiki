//! Re-solve hydrogen transfers around pinned pairs, and tell a guess from a
//! clear least-motion choice.
//!
//! The route itself is geometric: the complete assignment with the least
//! summed squared drawing distance. Whether that route is a guess is decided
//! against that optimum and up to the symmetry of the reaction, so redrawing
//! an equivalent molecule only changes the answer when the distance ratio
//! crosses [`NEAR_TIE`].
use super::{Participant, Side, TsPlan, prepare, side_drawing};
use crate::chemistry::stereo::cip::label as cip;
use crate::document::{Atom, Document};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Another route whose summed squared drawing distances stay within this
/// factor of the shortest one (about 10% in distance) is as plausible.
pub const NEAR_TIE: f64 = 1.2;
/// Steps of the whole ambiguity check, routes and symmetries together,
/// before it gives up and asks for a pin.
const MAX_STEPS: usize = 50_000;
/// Donor × acceptor pairs the check takes on; its search recurses once per
/// pair, so this also bounds its depth.
const MAX_PAIRS: usize = 256;

/// Why least motion cannot settle the unpinned hydrogens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ambiguity {
    /// A chemically different route moves them about as little.
    NearTie,
    /// Too many routes to compare.
    TooMany,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfers {
    /// Start-side (donor, acceptor) drawing IDs, pins first, one per hydrogen.
    pub moves: Vec<(u64, u64)>,
    pub ambiguous: Option<Ambiguity>,
}

/// Why a pin does not fit, in the search direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinRefusal {
    /// The donor has no hydrogen left to give; otherwise the acceptor has
    /// no room left.
    pub donor: bool,
    /// The site moves hydrogen, but other pins already use all of it.
    pub pinned: bool,
}

/// Re-solve `plan.hydrogen_moves` with `pins`, start-side (donor, acceptor)
/// pairs of one hydrogen each, fixed. A pin that does not fit returns its
/// index. `doc` must hold both sides of `arrow`'s reaction.
pub fn pin_transfers(
    doc: &Document,
    arrow: u64,
    plan: &TsPlan,
    pins: &[(u64, u64)],
) -> Result<Transfers, (usize, PinRefusal)> {
    pin_transfers_within(doc, arrow, plan, pins, MAX_STEPS)
}

pub(super) fn pin_transfers_within(
    doc: &Document,
    arrow: u64,
    plan: &TsPlan,
    pins: &[(u64, u64)],
    budget: usize,
) -> Result<Transfers, (usize, PinRefusal)> {
    let tally = |ids: &mut dyn Iterator<Item = u64>| {
        let mut counts = BTreeMap::<u64, usize>::new();
        for id in ids {
            *counts.entry(id).or_default() += 1;
        }
        counts
    };
    let mut donors = tally(&mut plan.hydrogen_moves.iter().map(|m| m.0));
    let mut acceptors = tally(&mut plan.hydrogen_moves.iter().map(|m| m.1));
    let (gives, takes) = (donors.clone(), acceptors.clone());
    let left = |counts: &BTreeMap<u64, usize>, id| counts.get(&id).copied().unwrap_or(0);
    for (index, &(donor, acceptor)) in pins.iter().enumerate() {
        let refusal = if left(&donors, donor) == 0 {
            PinRefusal {
                donor: true,
                pinned: gives.contains_key(&donor),
            }
        } else if left(&acceptors, acceptor) == 0 {
            PinRefusal {
                donor: false,
                pinned: takes.contains_key(&acceptor),
            }
        } else {
            for (counts, id) in [(&mut donors, donor), (&mut acceptors, acceptor)] {
                counts.entry(id).and_modify(|count| *count -= 1);
            }
            continue;
        };
        return Err((index, refusal));
    }
    let sites = |counts: BTreeMap<u64, usize>| {
        let mut sites: Vec<_> = counts
            .into_iter()
            .filter(|&(_, count)| count > 0)
            .filter_map(|(id, count)| Some((doc.atom(id)?, count)))
            .collect();
        // By drawing ID, so renumbering the map keeps exact ties.
        sites.sort_by_key(|(atom, _)| atom.id);
        sites
    };
    let (donors, acceptors) = (sites(donors), sites(acceptors));
    let rest = shortest_route(&donors, &acceptors);
    let ambiguous = if donors.len() * acceptors.len() > MAX_PAIRS
        || plan.start_atoms.len() > super::MAX_TS_ATOMS
    {
        Some(Ambiguity::TooMany)
    } else if donors.len() > 1 && acceptors.len() > 1 {
        let route: Vec<_> = pins.iter().chain(&rest).copied().collect();
        Choice::new(doc, arrow, plan, pins, &donors, &acceptors, budget).ambiguity(&route)
    } else {
        None
    };
    Ok(Transfers {
        moves: pins.iter().copied().chain(rest).collect(),
        ambiguous,
    })
}

fn squared_distance(a: &Atom, b: &Atom) -> f64 {
    let dx = f64::from(a.position.x) - f64::from(b.position.x);
    let dy = f64::from(a.position.y) - f64::from(b.position.y);
    dx * dx + dy * dy
}

fn units<'a>(sites: &[(&'a Atom, usize)]) -> Vec<&'a Atom> {
    sites
        .iter()
        .flat_map(|&(atom, count)| std::iter::repeat_n(atom, count))
        .collect()
}

fn cost_matrix(rows: &[&Atom], columns: &[&Atom]) -> Vec<Vec<f64>> {
    rows.iter()
        .map(|row| {
            columns
                .iter()
                .map(|column| squared_distance(row, column))
                .collect()
        })
        .collect()
}

/// The complete route with the least summed squared drawing distance.
pub(super) fn shortest_route(
    donors: &[(&Atom, usize)],
    acceptors: &[(&Atom, usize)],
) -> Vec<(u64, u64)> {
    let (rows, columns) = (units(donors), units(acceptors));
    assignment(&cost_matrix(&rows, &columns))
        .into_iter()
        .zip(&rows)
        .filter_map(|(column, row)| Some((row.id, columns.get(column)?.id)))
        .collect()
}

/// The column of each row in the one-to-one assignment of least total cost
/// of a square matrix, by the Kuhn–Munkres algorithm with potentials. Every
/// row gets a column.
#[allow(clippy::indexing_slicing)] // Every index stays at or below n by construction.
fn assignment(cost: &[Vec<f64>]) -> Vec<usize> {
    let n = cost.len();
    if n == 0 || cost.iter().any(|row| row.len() != n) {
        return Vec::new();
    }
    let (mut u, mut v) = (vec![0.; n + 1], vec![0.; n + 1]);
    // matched[j]: the row (from 1) holding column j (from 1); 0 is free.
    let (mut matched, mut way) = (vec![0; n + 1], vec![0; n + 1]);
    for i in 1..=n {
        matched[0] = i;
        let mut column = 0;
        let mut least = vec![f64::INFINITY; n + 1];
        let mut used = vec![false; n + 1];
        loop {
            used[column] = true;
            let row = matched[column];
            let mut delta = f64::INFINITY;
            let mut next = 0;
            for j in 1..=n {
                if !used[j] {
                    let reduced = cost[row - 1][j - 1] - u[row] - v[j];
                    if reduced < least[j] {
                        least[j] = reduced;
                        way[j] = column;
                    }
                    if least[j] < delta {
                        delta = least[j];
                        next = j;
                    }
                }
            }
            for j in 0..=n {
                if used[j] {
                    u[matched[j]] += delta;
                    v[j] -= delta;
                } else {
                    least[j] -= delta;
                }
            }
            column = next;
            if matched[column] == 0 {
                break;
            }
        }
        while column != 0 {
            let previous = way[column];
            matched[column] = matched[previous];
            column = previous;
        }
    }
    let mut columns = vec![0; n];
    for j in 1..=n {
        columns[matched[j] - 1] = j - 1;
    }
    columns
}

/// The check ran out of steps: too many ways to compare.
struct Exhausted;

fn spend(budget: &mut usize) -> Result<(), Exhausted> {
    *budget = budget.checked_sub(1).ok_or(Exhausted)?;
    Ok(())
}

/// What a symmetry keeps for each move: the colours of donor and acceptor
/// and the bonds between them.
type Class = (u32, u32, usize);

/// Routes about as short as the shortest, searched for one that is not the
/// chosen route seen through a symmetry of the reaction.
struct Choice<'a> {
    symmetry: Symmetry,
    /// Pinned moves, part of every route.
    pins: &'a [(u64, u64)],
    /// Per donor: its ID, hydrogen count, and the cost of each acceptor.
    donors: Vec<(u64, usize, Vec<f64>)>,
    acceptors: Vec<u64>,
    room: Vec<usize>,
    picked: Vec<(usize, usize, usize)>,
    limit: f64,
    chosen: Vec<(u64, u64)>,
    classes: Vec<Class>,
    budget: usize,
}

impl<'a> Choice<'a> {
    fn new(
        doc: &Document,
        arrow: u64,
        plan: &TsPlan,
        pins: &'a [(u64, u64)],
        donors: &[(&Atom, usize)],
        acceptors: &[(&Atom, usize)],
        budget: usize,
    ) -> Self {
        let least: f64 = shortest_route(donors, acceptors)
            .iter()
            .filter_map(|&(d, a)| Some(squared_distance(doc.atom(d)?, doc.atom(a)?)))
            .sum();
        Self {
            symmetry: Symmetry::new(doc, arrow, plan),
            pins,
            donors: donors
                .iter()
                .map(|&(d, count)| {
                    let costs = acceptors
                        .iter()
                        .map(|&(a, _)| squared_distance(d, a))
                        .collect();
                    (d.id, count, costs)
                })
                .collect(),
            acceptors: acceptors.iter().map(|(a, _)| a.id).collect(),
            room: acceptors.iter().map(|&(_, count)| count).collect(),
            picked: Vec::new(),
            limit: least * NEAR_TIE + 1e-6,
            chosen: Vec::new(),
            classes: Vec::new(),
            budget,
        }
    }

    fn ambiguity(mut self, chosen: &[(u64, u64)]) -> Option<Ambiguity> {
        self.chosen = chosen.to_vec();
        self.chosen.sort_unstable();
        self.classes = self.symmetry.classes(&self.chosen);
        let first = self.donors.first().map_or(0, |&(_, count, _)| count);
        match self.walk(0, 0, first, 0.) {
            Ok(true) => Some(Ambiguity::NearTie),
            Ok(false) => None,
            Err(Exhausted) => Some(Ambiguity::TooMany),
        }
    }

    /// Give donor `donor` its remaining `left` hydrogens from acceptor
    /// `acceptor` onward, then the next donors.
    /// Whether a chemically different route fits the limit.
    fn walk(
        &mut self,
        donor: usize,
        acceptor: usize,
        left: usize,
        spent: f64,
    ) -> Result<bool, Exhausted> {
        if spent > self.limit {
            return Ok(false);
        }
        spend(&mut self.budget)?;
        if left == 0 {
            let next = donor + 1;
            return match self.donors.get(next) {
                Some(&(_, count, _)) => self.walk(next, 0, count, spent),
                None => self.differs(),
            };
        }
        let cost = self
            .donors
            .get(donor)
            .and_then(|(_, _, costs)| costs.get(acceptor))
            .copied();
        let (Some(cost), Some(&room)) = (cost, self.room.get(acceptor)) else {
            return Ok(false);
        };
        for count in (0..=left.min(room)).rev() {
            if let Some(room) = self.room.get_mut(acceptor) {
                *room -= count;
            }
            self.picked.push((donor, acceptor, count));
            let found = self.walk(
                donor,
                acceptor + 1,
                left - count,
                spent + count as f64 * cost,
            );
            self.picked.pop();
            if let Some(room) = self.room.get_mut(acceptor) {
                *room += count;
            }
            if !matches!(found, Ok(false)) {
                return found;
            }
        }
        Ok(false)
    }

    /// The route picked so far is complete: is it chemically another route?
    fn differs(&mut self) -> Result<bool, Exhausted> {
        let mut route: Vec<_> = self.pins.to_vec();
        for &(d, a, count) in &self.picked {
            if let (Some(&(donor, ..)), Some(&acceptor)) =
                (self.donors.get(d), self.acceptors.get(a))
            {
                route.extend(std::iter::repeat_n((donor, acceptor), count));
            }
        }
        route.sort_unstable();
        if route == self.chosen || self.symmetry.classes(&route) != self.classes {
            return Ok(route != self.chosen);
        }
        Ok(!self.symmetry.maps(&route, &self.chosen, &mut self.budget)?)
    }
}

/// The reaction as one graph over the start side's mapped atoms: each atom
/// labelled by both sides' identity, CIP centre descriptor and hydrogen
/// change, each pair by
/// both sides' bond order and wedge, and each double bond by its prepared
/// cis/trans stereo on both sides. Its automorphisms are the symmetries
/// that keep both endpoints, every bond change and the drawn stereo.
struct Symmetry {
    index: BTreeMap<u64, usize>,
    /// Interned labels of ordered atom pairs; 0 means no bond on either side.
    pairs: Vec<Vec<u32>>,
    /// Per side, (x, a, b, y) → whether x and y are cis across the double
    /// bond a=b; listed both ways round.
    stereo: [BTreeMap<[usize; 4], bool>; 2],
    colours: Vec<u32>,
    neighbours: Vec<Vec<usize>>,
    /// Bonds on the shortest path between atoms, on either side.
    path: Vec<BTreeMap<usize, usize>>,
}

impl Symmetry {
    fn new(doc: &Document, arrow: u64, plan: &TsPlan) -> Self {
        let atoms: Vec<&Atom> = plan
            .start_atoms
            .iter()
            .filter_map(|&id| doc.atom(id))
            .filter(|atom| atom.map_num != 0)
            .collect();
        let n = atoms.len();
        let index: BTreeMap<u64, usize> = atoms
            .iter()
            .enumerate()
            .map(|(i, atom)| (atom.id, i))
            .collect();
        // The other side of this arrow's reaction, by map number.
        // Calculation-only H₂ atoms there are left out, like the start
        // side's unmapped hydrogens.
        let by_map: BTreeMap<u32, usize> = atoms
            .iter()
            .enumerate()
            .map(|(i, atom)| (atom.map_num, i))
            .collect();
        let ids = |participants: &[Participant]| -> BTreeSet<u64> {
            participants
                .iter()
                .flat_map(|participant| participant.atoms.iter().copied())
                .collect()
        };
        let other_side = doc
            .reactions
            .iter()
            .find(|reaction| reaction.arrow == arrow)
            .map(|reaction| match plan.start {
                Side::Reactant => ids(&reaction.products),
                Side::Product => ids(&reaction.reactants),
            })
            .unwrap_or_default();
        let mut twins: Vec<Option<&Atom>> = vec![None; n];
        let mut other = BTreeMap::<u64, usize>::new();
        for &id in &other_side {
            if let Some(atom) = doc.atom(id).filter(|atom| atom.map_num != 0)
                && let Some(&i) = by_map.get(&atom.map_num)
                && let Some(twin) = twins.get_mut(i)
            {
                *twin = Some(atom);
                other.insert(id, i);
            }
        }
        let (mut gives, mut takes) = (vec![0; n], vec![0; n]);
        for &(d, a) in &plan.hydrogen_moves {
            for (counts, id) in [(&mut gives, d), (&mut takes, a)] {
                if let Some(count) = index.get(&id).and_then(|&i| counts.get_mut(i)) {
                    *count += 1;
                }
            }
        }
        // Each pair's bond on the start side and on the other side: order,
        // style and, for a wedge or hash, its stereo atom, the narrow end.
        type Drawn = Option<(u8, String, Option<usize>)>;
        let mut bonds = BTreeMap::<(usize, usize), [Drawn; 2]>::new();
        for bond in &doc.bonds {
            for (side, ids) in [(0, &index), (1, &other)] {
                if let (Some(&a), Some(&b)) = (ids.get(&bond.a), ids.get(&bond.b)) {
                    // Only a wedge or hash single bond points; wavy, crossed
                    // and plain bonds read the same from either end.
                    let directional = bond.order == 1
                        && matches!(
                            bond.display.as_str(),
                            "wedge" | "hollow_wedge" | "bold" | "hash" | "hashed"
                        );
                    let entry = bonds.entry((a.min(b), a.max(b))).or_default();
                    if let Some(slot) = entry.get_mut(side) {
                        *slot = Some((bond.order, bond.display.clone(), directional.then_some(a)));
                    }
                }
            }
        }
        // Each side's double-bond stereo as chemistry preparation keeps it:
        // drawn geometry, E/Z or cis/trans labels, and unknown. Unknown or
        // absent stereo says nothing, so it never tells two routes apart.
        let mut stereo: [BTreeMap<[usize; 4], bool>; 2] = Default::default();
        // Each side's CIP centre descriptors (R, S, r, s) by symmetry index;
        // a centre with no descriptor says nothing.
        let mut centres: [BTreeMap<usize, String>; 2] = Default::default();
        let members = [
            plan.start_atoms.clone(),
            other_side.iter().copied().collect::<Vec<_>>(),
        ];
        for (((map, codes), members), ids) in stereo
            .iter_mut()
            .zip(centres.iter_mut())
            .zip(&members)
            .zip([&index, &other])
        {
            let Ok(prepared) = side_drawing(doc, members).and_then(|part| prepare(&part)) else {
                continue;
            };
            let graph = &prepared.state.graph;
            let id = |i: usize| ids.get(prepared.ids.get(i)?).copied();
            if let Ok(assigned) = cip::assign(&prepared.state, &Default::default()) {
                for (i, atom) in assigned.state.properties.atoms.iter().enumerate() {
                    if let (Some(index), Some(code)) = (id(i), atom.cip_code.as_ref()) {
                        codes.insert(index, code.clone());
                    }
                }
            }
            let around = |atom: usize, not: usize| -> Vec<usize> {
                graph
                    .bonds
                    .iter()
                    .filter_map(|bond| match (bond.a == atom, bond.b == atom) {
                        (true, _) => Some(bond.b),
                        (_, true) => Some(bond.a),
                        _ => None,
                    })
                    .filter(|&other| other != not)
                    .collect()
            };
            // A double bond in a ring of under eight atoms, or in a
            // cumulene, has no E or Z here, whatever a stored tag says.
            let small_ring = |a: usize, b: usize| {
                prepared
                    .state
                    .rings
                    .atoms
                    .iter()
                    .any(|ring| ring.len() < 8 && ring.contains(&a) && ring.contains(&b))
            };
            let doubles = |atom: usize| {
                graph
                    .bonds
                    .iter()
                    .filter(|bond| bond.order == 2 && (bond.a == atom || bond.b == atom))
                    .count()
            };
            for (bond, meta) in graph.bonds.iter().zip(&prepared.state.metadata.bonds) {
                if small_ring(bond.a, bond.b) || doubles(bond.a) > 1 || doubles(bond.b) > 1 {
                    continue;
                }
                // Z and cis put the two carriers on one side; E and trans apart.
                let cis = match meta.stereo {
                    2 | 4 => true,
                    3 | 5 => false,
                    _ => continue,
                };
                let &[first, second] = meta.stereo_atoms.as_slice() else {
                    continue;
                };
                if meta.unknown_stereo {
                    continue;
                }
                let (ends_a, ends_b) = (around(bond.a, bond.b), around(bond.b, bond.a));
                let (carrier_a, carrier_b) = if ends_a.contains(&first) {
                    (first, second)
                } else {
                    (second, first)
                };
                for &x in &ends_a {
                    for &y in &ends_b {
                        // Each other substituent flips the relation once.
                        let same = cis ^ (x != carrier_a) ^ (y != carrier_b);
                        if let (Some(x), Some(a), Some(b), Some(y)) =
                            (id(x), id(bond.a), id(bond.b), id(y))
                        {
                            map.insert([x, a, b, y], same);
                            map.insert([y, b, a, x], same);
                        }
                    }
                }
            }
        }
        let mut labels = BTreeMap::<String, u32>::new();
        let mut pairs = vec![vec![0; n]; n];
        let mut neighbours = vec![Vec::new(); n];
        for (&(low, high), sides) in &bonds {
            for (from, to) in [(low, high), (high, low)] {
                let label = sides
                    .iter()
                    .map(|side| match side {
                        Some((order, style, Some(narrow))) => {
                            format!("{order}:{style}:{}", *narrow == from)
                        }
                        Some((order, _, None)) => order.to_string(),
                        None => "-".into(),
                    })
                    .collect::<Vec<_>>()
                    .join("|");
                let next = labels.len() as u32 + 1;
                let code = *labels.entry(label).or_insert(next);
                if let Some(cell) = pairs.get_mut(from).and_then(|row| row.get_mut(to)) {
                    *cell = code;
                }
                if let Some(list) = neighbours.get_mut(from) {
                    list.push(to);
                }
            }
        }
        let mut atom_labels = BTreeMap::<String, u32>::new();
        let colours = atoms
            .iter()
            .enumerate()
            .map(|(i, atom)| {
                let twin = twins.get(i).copied().flatten();
                let centre = |side: usize| {
                    centres
                        .get(side)
                        .and_then(|codes| codes.get(&i))
                        .map_or("", String::as_str)
                };
                let label = format!(
                    "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
                    centre(0),
                    centre(1),
                    atom.element,
                    atom.isotope,
                    atom.charge,
                    atom.radical_electrons,
                    twin.map_or(0, |o| o.charge),
                    twin.map_or(0, |o| o.radical_electrons),
                    gives.get(i).copied().unwrap_or(0),
                    takes.get(i).copied().unwrap_or(0),
                );
                let next = atom_labels.len() as u32;
                *atom_labels.entry(label).or_insert(next)
            })
            .collect();
        let path = (0..n)
            .map(|start| {
                let mut seen = BTreeMap::from([(start, 0)]);
                let mut queue = VecDeque::from([(start, 0)]);
                while let Some((at, steps)) = queue.pop_front() {
                    for &next in neighbours.get(at).into_iter().flatten() {
                        if let std::collections::btree_map::Entry::Vacant(entry) = seen.entry(next)
                        {
                            entry.insert(steps + 1);
                            queue.push_back((next, steps + 1));
                        }
                    }
                }
                seen
            })
            .collect();
        let mut symmetry = Self {
            index,
            pairs,
            stereo,
            colours,
            neighbours,
            path,
        };
        symmetry.refine();
        symmetry
    }

    fn pair(&self, a: usize, b: usize) -> u32 {
        self.pairs
            .get(a)
            .and_then(|row| row.get(b))
            .copied()
            .unwrap_or(0)
    }

    /// Colour refinement: atoms keep one colour only while their labelled
    /// neighbourhoods match.
    fn refine(&mut self) {
        loop {
            let signatures: Vec<(u32, Vec<(u32, u32)>)> = (0..self.colours.len())
                .map(|a| {
                    let mut around: Vec<_> = self
                        .neighbours
                        .get(a)
                        .into_iter()
                        .flatten()
                        .map(|&b| (self.pair(a, b), self.colours.get(b).copied().unwrap_or(0)))
                        .collect();
                    around.sort_unstable();
                    (self.colours.get(a).copied().unwrap_or(0), around)
                })
                .collect();
            let distinct: Vec<_> = signatures
                .iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let next: Vec<u32> = signatures
                .iter()
                .map(|signature| distinct.binary_search(&signature).unwrap_or(0) as u32)
                .collect();
            let count = |colours: &[u32]| colours.iter().collect::<BTreeSet<_>>().len();
            let done = count(&next) == count(&self.colours);
            self.colours = next;
            if done {
                return;
            }
        }
    }

    /// Each move's donor and acceptor colours and the bonds between them,
    /// sorted: equal for two routes one symmetry maps onto the other.
    fn classes(&self, route: &[(u64, u64)]) -> Vec<Class> {
        let mut classes: Vec<_> = route
            .iter()
            .map(|(d, a)| {
                let (d, a) = (self.index.get(d).copied(), self.index.get(a).copied());
                let colour = |i: Option<usize>| i.and_then(|i| self.colours.get(i).copied());
                let apart = d
                    .zip(a)
                    .and_then(|(d, a)| self.path.get(d)?.get(&a).copied());
                (
                    colour(d).unwrap_or(u32::MAX),
                    colour(a).unwrap_or(u32::MAX),
                    apart.unwrap_or(usize::MAX),
                )
            })
            .collect();
        classes.sort_unstable();
        classes
    }

    /// Whether some symmetry of the reaction maps route `from` onto `to`.
    fn maps(
        &self,
        from: &[(u64, u64)],
        to: &[(u64, u64)],
        budget: &mut usize,
    ) -> Result<bool, Exhausted> {
        let indices = |route: &[(u64, u64)]| -> Option<Vec<(usize, usize)>> {
            route
                .iter()
                .map(|(d, a)| Some((*self.index.get(d)?, *self.index.get(a)?)))
                .collect()
        };
        let (Some(from), Some(mut to)) = (indices(from), indices(to)) else {
            return Ok(false);
        };
        to.sort_unstable();
        // Route atoms first, then outward, so the route is checked early.
        let mut order: Vec<usize> = Vec::new();
        for &(d, a) in &from {
            for atom in [d, a] {
                if !order.contains(&atom) {
                    order.push(atom);
                }
            }
        }
        let route_atoms = order.len();
        let mut queue: VecDeque<usize> = order.iter().copied().collect();
        while let Some(at) = queue.pop_front() {
            for &next in self.neighbours.get(at).into_iter().flatten() {
                if !order.contains(&next) {
                    order.push(next);
                    queue.push_back(next);
                }
            }
        }
        for atom in 0..self.colours.len() {
            if !order.contains(&atom) {
                order.push(atom);
            }
        }
        Mapping {
            symmetry: self,
            order,
            route_atoms,
            from,
            to,
            image: vec![None; self.colours.len()],
            used: vec![false; self.colours.len()],
            budget,
        }
        .extend(0)
    }
}

/// A partial symmetry, extended one atom at a time.
struct Mapping<'a> {
    symmetry: &'a Symmetry,
    order: Vec<usize>,
    route_atoms: usize,
    from: Vec<(usize, usize)>,
    to: Vec<(usize, usize)>,
    image: Vec<Option<usize>>,
    used: Vec<bool>,
    budget: &'a mut usize,
}

impl Mapping<'_> {
    fn extend(&mut self, depth: usize) -> Result<bool, Exhausted> {
        spend(self.budget)?;
        if depth == self.route_atoms && !self.route_matches() {
            return Ok(false);
        }
        let Some(&atom) = self.order.get(depth) else {
            return Ok(self.stereo_kept());
        };
        let colour = self.symmetry.colours.get(atom).copied();
        for candidate in 0..self.symmetry.colours.len() {
            if self.used.get(candidate) != Some(&false)
                || self.symmetry.colours.get(candidate).copied() != colour
                || !self.consistent(atom, candidate, depth)
            {
                continue;
            }
            self.set(atom, candidate, true);
            if self.extend(depth + 1)? {
                return Ok(true);
            }
            self.set(atom, candidate, false);
        }
        Ok(false)
    }

    /// The complete mapping keeps every double bond's drawn cis/trans.
    fn stereo_kept(&self) -> bool {
        let image = |atom: usize| self.image.get(atom).copied().flatten();
        self.symmetry.stereo.iter().all(|side| {
            side.iter().all(|(quad, cis)| {
                let mapped: Option<Vec<usize>> = quad.iter().map(|&atom| image(atom)).collect();
                mapped
                    .and_then(|mapped| <[usize; 4]>::try_from(mapped).ok())
                    .and_then(|mapped| side.get(&mapped))
                    == Some(cis)
            })
        })
    }

    fn set(&mut self, atom: usize, image: usize, on: bool) {
        if let Some(slot) = self.image.get_mut(atom) {
            *slot = on.then_some(image);
        }
        if let Some(used) = self.used.get_mut(image) {
            *used = on;
        }
    }

    /// Every pair with an atom already mapped keeps its label, bonded or not.
    fn consistent(&self, atom: usize, candidate: usize, depth: usize) -> bool {
        self.order.iter().take(depth).all(|&other| {
            self.image
                .get(other)
                .copied()
                .flatten()
                .is_some_and(|image| {
                    self.symmetry.pair(atom, other) == self.symmetry.pair(candidate, image)
                        && self.symmetry.pair(other, atom) == self.symmetry.pair(image, candidate)
                })
        })
    }

    fn route_matches(&self) -> bool {
        let image = |atom: usize| self.image.get(atom).copied().flatten();
        let mut mapped: Option<Vec<_>> = self
            .from
            .iter()
            .map(|&(d, a)| Some((image(d)?, image(a)?)))
            .collect();
        if let Some(mapped) = &mut mapped {
            mapped.sort_unstable();
        }
        mapped.as_ref() == Some(&self.to)
    }
}
