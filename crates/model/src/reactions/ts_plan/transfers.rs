//! Re-solve hydrogen transfers around pinned pairs, and tell a guess from a
//! clear least-motion choice.
//!
//! The route itself is geometric: the assignment with the least summed
//! squared drawing distance, ties going to donors and acceptors in map order.
//! Whether that route is a guess is decided against the true optimum and up
//! to the symmetry of the reaction, so redrawing an equivalent molecule only
//! changes the answer when the distance ratio crosses [`NEAR_TIE`].
use super::{Participant, Side, TsPlan};
use crate::document::{Atom, Document};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Another route whose summed squared drawing distances stay within this
/// factor of the shortest one (about 10% in distance) is as plausible.
pub const NEAR_TIE: f64 = 1.2;
/// Partial routes explored before a large rearrangement counts as too many.
const MAX_STEPS: usize = 20_000;
/// Partial symmetry mappings tried before two routes count as different.
const MAX_SYMMETRY_STEPS: usize = 100_000;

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
/// index. `doc` must hold both sides of the plan's reaction.
pub fn pin_transfers(
    doc: &Document,
    plan: &TsPlan,
    pins: &[(u64, u64)],
) -> Result<Transfers, (usize, PinRefusal)> {
    pin_transfers_within(doc, plan, pins, MAX_STEPS)
}

pub(super) fn pin_transfers_within(
    doc: &Document,
    plan: &TsPlan,
    pins: &[(u64, u64)],
    max_steps: usize,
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
        sites.sort_by_key(|(atom, _)| (atom.map_num, atom.id));
        sites
    };
    let (donors, acceptors) = (sites(donors), sites(acceptors));
    let rest = shortest_route(&donors, &acceptors);
    let ambiguous = if donors.len() > 1 && acceptors.len() > 1 {
        let route: Vec<_> = pins.iter().chain(&rest).copied().collect();
        Choice::new(doc, plan, pins, &donors, &acceptors, max_steps).ambiguity(&route)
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

/// The route with the least summed squared drawing distance. Among equal
/// routes, each donor in map order takes the first acceptor in map order
/// that keeps the total least.
pub(super) fn shortest_route(
    donors: &[(&Atom, usize)],
    acceptors: &[(&Atom, usize)],
) -> Vec<(u64, u64)> {
    let rows = units(donors);
    let mut columns = units(acceptors);
    let mut left = least_cost(&cost_matrix(&rows, &columns));
    let mut moves = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let rest = rows.get(index + 1..).unwrap_or_default();
        let tolerance = 1e-9 * left.abs().max(1.);
        let fits = |j: usize| {
            let mut others = columns.clone();
            let column = others.remove(j);
            squared_distance(row, column) + least_cost(&cost_matrix(rest, &others))
                <= left + tolerance
        };
        let Some(j) = (0..columns.len()).find(|&j| fits(j)) else {
            break;
        };
        let column = columns.remove(j);
        left -= squared_distance(row, column);
        moves.push((row.id, column.id));
    }
    moves
}

/// The least total cost of a one-to-one assignment in a square matrix, by
/// the Kuhn–Munkres algorithm with potentials.
#[allow(clippy::indexing_slicing)] // Every index stays at or below n by construction.
fn least_cost(cost: &[Vec<f64>]) -> f64 {
    let n = cost.len();
    if n == 0 || cost.iter().any(|row| row.len() != n) {
        return 0.;
    }
    let (mut u, mut v) = (vec![0.; n + 1], vec![0.; n + 1]);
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
    -v[0]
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
    steps: usize,
    max_steps: usize,
}

impl<'a> Choice<'a> {
    fn new(
        doc: &Document,
        plan: &TsPlan,
        pins: &'a [(u64, u64)],
        donors: &[(&Atom, usize)],
        acceptors: &[(&Atom, usize)],
        max_steps: usize,
    ) -> Self {
        let least = least_cost(&cost_matrix(&units(donors), &units(acceptors)));
        Self {
            symmetry: Symmetry::new(doc, plan),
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
            steps: 0,
            max_steps,
        }
    }

    fn ambiguity(mut self, chosen: &[(u64, u64)]) -> Option<Ambiguity> {
        self.chosen = chosen.to_vec();
        self.chosen.sort_unstable();
        self.classes = self.symmetry.classes(&self.chosen);
        let first = self.donors.first().map_or(0, |&(_, count, _)| count);
        self.walk(0, 0, first, 0.)
    }

    /// Give donor `donor` its remaining `left` hydrogens from acceptor
    /// `acceptor` onward, then the next donors.
    fn walk(
        &mut self,
        donor: usize,
        acceptor: usize,
        left: usize,
        spent: f64,
    ) -> Option<Ambiguity> {
        if spent > self.limit {
            return None;
        }
        self.steps += 1;
        if self.steps > self.max_steps {
            return Some(Ambiguity::TooMany);
        }
        if left == 0 {
            let next = donor + 1;
            return match self.donors.get(next) {
                Some(&(_, count, _)) => self.walk(next, 0, count, spent),
                None => self.differs().then_some(Ambiguity::NearTie),
            };
        }
        let cost = self
            .donors
            .get(donor)
            .and_then(|(_, _, costs)| costs.get(acceptor))
            .copied();
        let (Some(cost), Some(&room)) = (cost, self.room.get(acceptor)) else {
            return None;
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
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// The route picked so far is complete: is it chemically another route?
    fn differs(&self) -> bool {
        let mut route: Vec<_> = self.pins.to_vec();
        for &(d, a, count) in &self.picked {
            if let (Some(&(donor, ..)), Some(&acceptor)) =
                (self.donors.get(d), self.acceptors.get(a))
            {
                route.extend(std::iter::repeat_n((donor, acceptor), count));
            }
        }
        route.sort_unstable();
        route != self.chosen
            && (self.symmetry.classes(&route) != self.classes
                || !self.symmetry.maps(&route, &self.chosen))
    }
}

/// The reaction as one graph over the start side's mapped atoms: each atom
/// labelled by both sides' identity and its hydrogen change, each pair by
/// both sides' bond, with order and drawn stereo style read from each end.
/// Its automorphisms are the symmetries that keep both endpoints and every
/// bond change.
struct Symmetry {
    index: BTreeMap<u64, usize>,
    /// Interned labels of ordered atom pairs; 0 means no bond on either side.
    pairs: Vec<Vec<u32>>,
    colours: Vec<u32>,
    neighbours: Vec<Vec<usize>>,
    /// Bonds on the shortest path between atoms, on either side.
    path: Vec<BTreeMap<usize, usize>>,
}

impl Symmetry {
    fn new(doc: &Document, plan: &TsPlan) -> Self {
        let start: BTreeSet<_> = plan.start_atoms.iter().copied().collect();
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
        // The other side of the reaction holding the start atoms, by map
        // number. Calculation-only H₂ atoms there are left out, like the
        // start side's unmapped hydrogens.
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
            .find_map(|reaction| {
                let (own, other) = match plan.start {
                    Side::Reactant => (&reaction.reactants, &reaction.products),
                    Side::Product => (&reaction.products, &reaction.reactants),
                };
                start.is_subset(&ids(own)).then(|| ids(other))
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
        // style, and whether a styled bond starts at the lower index, the
        // narrow end of a wedge.
        type Drawn = Option<(u8, String, bool)>;
        let mut bonds = BTreeMap::<(usize, usize), [Drawn; 2]>::new();
        for bond in &doc.bonds {
            for (side, ids) in [(0, &index), (1, &other)] {
                if let (Some(&a), Some(&b)) = (ids.get(&bond.a), ids.get(&bond.b)) {
                    let plain = bond.display.is_empty() || bond.display == "plain";
                    let entry = bonds.entry((a.min(b), a.max(b))).or_default();
                    if let Some(slot) = entry.get_mut(side) {
                        *slot = Some((bond.order, bond.display.clone(), plain || a < b));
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
                        Some((order, style, forward)) => {
                            format!("{order}:{style}:{}", *forward == (from == low))
                        }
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
                let label = format!(
                    "{}:{}:{}:{}:{}:{}:{}:{}",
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
    /// Too long a search counts as no, so the user is asked.
    fn maps(&self, from: &[(u64, u64)], to: &[(u64, u64)]) -> bool {
        let indices = |route: &[(u64, u64)]| -> Option<Vec<(usize, usize)>> {
            route
                .iter()
                .map(|(d, a)| Some((*self.index.get(d)?, *self.index.get(a)?)))
                .collect()
        };
        let (Some(from), Some(mut to)) = (indices(from), indices(to)) else {
            return false;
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
            steps: 0,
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
    steps: usize,
}

impl Mapping<'_> {
    fn extend(&mut self, depth: usize) -> bool {
        self.steps += 1;
        if self.steps > MAX_SYMMETRY_STEPS || (depth == self.route_atoms && !self.route_matches()) {
            return false;
        }
        let Some(&atom) = self.order.get(depth) else {
            return true;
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
            if self.extend(depth + 1) {
                return true;
            }
            self.set(atom, candidate, false);
        }
        false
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
