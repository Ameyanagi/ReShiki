//! Bounded maximum-cardinality graph matching. Chemistry-changing properties
//! are preferences, never candidate filters. IDs only make traversal repeatable.
mod six_center_cycle;

use super::{
    MAX_MAP, cross_side_conflict, ids, reaction, same_isotope_element, unique,
    validate_edited_atoms,
};
use crate::{document::Document, reactions::Role};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
};

#[derive(Debug, Clone, Copy)]
pub struct Budget {
    pub states: u64,
    /// Charged candidate/augment/scoring/search work. Chemical preparation is
    /// bounded separately by input caps; this is not a wall-clock deadline.
    pub work: u64,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            states: 250_000,
            work: 20_000_000,
        }
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Score {
    pub heavy_adjacency: u32,
    pub adjacency: u32,
    /// All bond edits trace one alternating six-electron cycle.
    six_center_cycle: bool,
    pub unchanged_bonds: u32,
    pub changed_atoms: u32,
    pub property_delta: u64,
}
/// Most bonds kept first, then fewest hydrogen, charge and radical changes,
/// then a six-center bond-edit cycle, then most bond orders kept. Where π
/// bonds shift and no hydrogen moves, as in a Diels–Alder reaction, a map
/// that keeps a bond order by moving hydrogens is wrong.
impl Ord for Score {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (
            self.heavy_adjacency,
            self.adjacency,
            Reverse(self.property_delta),
            self.six_center_cycle,
            self.unchanged_bonds,
            Reverse(self.changed_atoms),
        )
            .cmp(&(
                other.heavy_adjacency,
                other.adjacency,
                Reverse(other.property_delta),
                other.six_center_cycle,
                other.unchanged_bonds,
                Reverse(other.changed_atoms),
            ))
    }
}
impl PartialOrd for Score {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
#[derive(Debug, Clone)]
pub struct Proposal {
    source: Document,
    /// The arrow of the reaction mapped.
    pub arrow: u64,
    assignments: Vec<(u64, u32)>,
    origins: Vec<(u64, crate::document::MapOrigin)>,
    pub pairs: Vec<(u64, u64)>,
    pub unmatched_reactants: usize,
    pub unmatched_products: usize,
    pub complete: bool,
    /// Review is needed for equal-best mappings or when an otherwise possible
    /// six-center cycle cannot be checked with the supported Kekulé assignments.
    pub multiple_best: bool,
    pub score: Score,
    pub states: u64,
}
fn snapshot(doc: &Document) -> Document {
    let mut source = doc.clone();
    crate::atom_labels::clear_computed(&mut source);
    for atom in &mut source.atoms {
        atom.label_h = 0;
    }
    source
}
impl Proposal {
    pub fn number(&self, atom: u64) -> Option<u32> {
        self.assignments
            .iter()
            .find(|(id, number)| *id == atom && *number != 0)
            .map(|(_, n)| *n)
    }
    pub fn current(&self, doc: &Document) -> bool {
        self.source == snapshot(doc)
    }
    pub fn apply(&self, doc: &Document, reviewed_uncertainty: bool) -> Result<Document, String> {
        if !self.current(doc) {
            return Err("The drawing changed; run Auto-map again".into());
        }
        if (!self.complete || self.multiple_best) && !reviewed_uncertainty {
            return Err("Review the ambiguous or budget-limited mapping before applying it".into());
        }
        let mut candidate = doc.clone();
        for (id, number) in &self.assignments {
            let atom = candidate
                .atom_mut(*id)
                .ok_or("A mapped atom is no longer available")?;
            if *number == 0 {
                atom.map_origin = Default::default();
            } else if atom.map_num != *number {
                atom.map_origin = crate::document::MapOrigin::Automatic;
            }
            atom.map_num = *number;
        }
        for &(id, origin) in &self.origins {
            candidate
                .atom_mut(id)
                .ok_or("Missing mapped atom")?
                .map_origin = origin;
        }
        let atoms: Vec<_> = self.assignments.iter().map(|(id, _)| *id).collect();
        validate_edited_atoms(&candidate, &atoms, doc)?;
        candidate.validate()?;
        Ok(candidate)
    }
}
#[derive(Debug)]
pub(crate) struct Atom {
    pub(crate) id: u64,
    pub(crate) element: String,
    isotope: u32,
    map: u32,
    charge: i32,
    h: u32,
    undrawn_h: u32,
    radical: u8,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BondClass {
    pub(crate) order: u8,
    donor: Option<usize>,
    /// Compare only; always false for reaction mapping.
    pub(crate) ring: bool,
}
#[derive(Debug)]
pub(crate) struct Graph {
    pub(crate) atoms: Vec<Atom>,
    pub(crate) edges: BTreeMap<(usize, usize), BondClass>,
    aromatic: Vec<six_center_cycle::System>,
    /// Compare's graphs: a bond is kept only as one of the same order and
    /// ring membership.
    strict: bool,
}
fn edge(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}
impl Graph {
    /// Compare's graph of one drawn molecule: atom maps and isotopes are
    /// ignored, as users edit them, and bonds know whether they are in a ring.
    pub(crate) fn compared(doc: &Document, ids: &[u64]) -> Result<Self, String> {
        let mut graph = Self::build(doc, ids, true)?;
        for atom in &mut graph.atoms {
            (atom.map, atom.isotope) = (0, 0);
        }
        let keys: Vec<(usize, usize)> = graph.edges.keys().copied().collect();
        let mut next = vec![Vec::new(); graph.atoms.len()];
        for &(a, b) in &keys {
            for (x, y) in [(a, b), (b, a)] {
                if let Some(list) = next.get_mut(x) {
                    list.push(y);
                }
            }
        }
        for &(a, b) in &keys {
            // In a ring when its ends stay joined without it.
            let (mut seen, mut stack) = (HashSet::from([a]), vec![a]);
            while let Some(at) = stack.pop() {
                for &n in next.get(at).into_iter().flatten() {
                    if edge(at, n) != (a, b) && seen.insert(n) {
                        stack.push(n);
                    }
                }
            }
            if let Some(class) = graph.edges.get_mut(&(a, b)) {
                class.ring = seen.contains(&b);
            }
        }
        Ok(graph)
    }
    /// The bond between `x` and `y` that a bond of `class` is kept as.
    fn kept(&self, x: usize, y: usize, class: &BondClass) -> Option<&BondClass> {
        self.edges
            .get(&edge(x, y))
            .filter(|other| !self.strict || (other.order, other.ring) == (class.order, class.ring))
    }
    fn build(doc: &Document, ids: &[u64], strict: bool) -> Result<Self, String> {
        let part = crate::editing::selection(doc, ids);
        if part.bonds.len() > 768 {
            return Err(
                "Auto-map exceeds the 768-bond input limit; map this reaction manually".into(),
            );
        }
        let molecule = crate::chemistry::document::prepare(&part)
            .map_err(|e| format!("Cannot map this reaction: {e}"))?;
        let mut atoms = Vec::new();
        for (i, id) in molecule.ids.iter().enumerate() {
            let a = doc.atom(*id).ok_or("Missing reaction atom")?;
            let chemical = molecule
                .state
                .graph
                .atoms
                .get(i)
                .ok_or("Missing chemical atom")?;
            let valence = molecule
                .state
                .valences
                .get(i)
                .ok_or("Missing chemical valence")?;
            let undrawn_h = u32::from(chemical.explicit_hydrogens) + valence.implicit_hydrogens;
            atoms.push(Atom {
                id: *id,
                element: a.element.clone(),
                isotope: a.isotope,
                map: a.map_num,
                charge: i32::from(chemical.charge),
                h: undrawn_h,
                undrawn_h,
                radical: chemical.radical_electrons,
            });
        }
        let edges: BTreeMap<_, _> = molecule
            .state
            .graph
            .bonds
            .iter()
            .filter(|b| b.order != 0)
            .map(|b| {
                (
                    edge(b.a, b.b),
                    BondClass {
                        order: if b.aromatic { 4 } else { b.order },
                        donor: (b.order == 5).then_some(b.a),
                        ring: false,
                    },
                )
            })
            .collect();
        // A hydrogen drawn as an atom counts like one in a label, so the
        // same molecule drawn either way keeps its hydrogen counts.
        for &(a, b) in edges.keys() {
            for (x, y) in [(a, b), (b, a)] {
                if atoms.get(y).is_some_and(|h: &Atom| h.element == "H")
                    && let Some(atom) = atoms.get_mut(x)
                {
                    atom.h += 1;
                }
            }
        }
        let aromatic = if !strict && edges.values().any(|bond| bond.order == 4) {
            let kekule = crate::chemistry::document::kekule(&molecule).ok();
            let orders = kekule.as_ref().map(|k| {
                k.assignment
                    .graph
                    .bonds
                    .iter()
                    .map(|b| (edge(b.a, b.b), b.order))
                    .collect()
            });
            six_center_cycle::systems(&atoms, &edges, orders.as_ref())
        } else {
            Vec::new()
        };
        Ok(Self {
            atoms,
            edges,
            aromatic,
            strict,
        })
    }
    fn heavy(&self, a: usize, b: usize) -> bool {
        self.atoms
            .get(a)
            .zip(self.atoms.get(b))
            .is_some_and(|(a, b)| a.element != "H" && b.element != "H")
    }
    fn degree(&self, a: usize) -> usize {
        self.edges
            .keys()
            .filter(|(i, j)| *i == a || *j == a)
            .count()
    }
}
fn can_pair(a: &Atom, b: &Atom) -> bool {
    same_isotope_element(&a.element, a.isotope, &b.element, b.isotope)
        && (a.map == 0 || b.map == 0 || a.map == b.map)
}
fn budget_error() -> String {
    "Auto-map search budget reached before a full correspondence was found; add manual anchors"
        .into()
}
fn charge(work: &mut u64, budget: Budget, n: u64) -> Result<(), String> {
    *work = work.saturating_add(n);
    if *work > budget.work {
        Err(budget_error())
    } else {
        Ok(())
    }
}
fn same_bond(
    a: &BondClass,
    b: &BondClass,
    map: &HashMap<usize, usize>,
    insert: Option<(usize, usize)>,
) -> bool {
    let donor = a.donor.and_then(|d| {
        insert
            .filter(|(s, _)| *s == d)
            .map(|(_, t)| t)
            .or_else(|| map.get(&d).copied())
    });
    a.order == b.order && donor == b.donor
}
fn augment(
    s: usize,
    domains: &[Vec<usize>],
    unavailable: &HashSet<usize>,
    seen: &mut HashSet<usize>,
    matched: &mut HashMap<usize, usize>,
    work: &mut u64,
    budget: Budget,
) -> Result<bool, String> {
    for t in domains.get(s).into_iter().flatten().copied() {
        charge(work, budget, 1)?;
        if unavailable.contains(&t) || !seen.insert(t) {
            continue;
        }
        let previous = matched.get(&t).copied();
        let possible = if let Some(p) = previous {
            augment(p, domains, unavailable, seen, matched, work, budget)?
        } else {
            true
        };
        if possible {
            matched.insert(t, s);
            return Ok(true);
        }
    }
    Ok(false)
}
/// Hydrogen, charge and radical changes between two paired atoms.
fn delta(a: &Atom, b: &Atom) -> u64 {
    u64::from(a.charge.abs_diff(b.charge))
        + u64::from(a.h.abs_diff(b.h))
        + u64::from(a.radical.abs_diff(b.radical))
}
fn score(
    source: &Graph,
    target: &Graph,
    map: &HashMap<usize, usize>,
    cycle_possible: bool,
    extra_work: &mut u64,
) -> Score {
    let mut result = Score::default();
    for (&(a, b), &order) in &source.edges {
        if let Some((x, y)) = map.get(&a).zip(map.get(&b))
            && let Some(other) = target.kept(*x, *y, &order)
        {
            result.adjacency += 1;
            result.heavy_adjacency += u32::from(source.heavy(a, b));
            result.unchanged_bonds += u32::from(same_bond(&order, other, map, None));
        }
    }
    let inverse: HashMap<_, _> = map.iter().map(|(a, b)| (*b, *a)).collect();
    for (&a, &b) in map {
        let Some((left, right)) = source.atoms.get(a).zip(target.atoms.get(b)) else {
            continue;
        };
        let delta = delta(left, right);
        result.property_delta += delta;
        let source_incident = source.edges.iter().filter(|((i, j), _)| *i == a || *j == a);
        let target_incident = target.edges.iter().filter(|((i, j), _)| *i == b || *j == b);
        let left_changed = source_incident.into_iter().any(|(&(i, j), order)| {
            let other = if i == a { j } else { i };
            map.get(&other).is_none_or(|mapped| {
                target
                    .edges
                    .get(&edge(b, *mapped))
                    .is_none_or(|other| !same_bond(order, other, map, None))
            })
        });
        let right_changed = target_incident.into_iter().any(|(&(i, j), order)| {
            let other = if i == b { j } else { i };
            inverse.get(&other).is_none_or(|mapped| {
                source
                    .edges
                    .get(&edge(a, *mapped))
                    .is_none_or(|source_bond| !same_bond(source_bond, order, map, None))
            })
        });
        result.changed_atoms += u32::from(delta != 0 || left_changed || right_changed);
    }
    result.six_center_cycle = cycle_possible
        && six_center_cycle::matches(source, target, map, &inverse, &result, extra_work);
    result
}
struct Search<'a> {
    source: &'a Graph,
    target: &'a Graph,
    domains: Vec<Vec<usize>>,
    /// Each source atom's fewest hydrogen, charge and radical changes over
    /// all its candidates.
    least: Vec<u64>,
    /// Each source atom's bonded neighbours.
    next: Vec<Vec<usize>>,
    k: usize,
    cycle_possible: bool,
    score_work: u64,
    map: HashMap<usize, usize>,
    used: HashSet<usize>,
    decided: HashSet<usize>,
    best: HashMap<usize, usize>,
    best_score: Score,
    multiple: bool,
    /// Compare's tie-break: each pairing's cost, source by target. Equal
    /// scores go to the lower total, then to the first found.
    ties: Option<Vec<Vec<u64>>>,
    cost: u64,
    best_cost: u64,
    states: u64,
    work: u64,
    budget: Budget,
    stopped: bool,
}
impl Search<'_> {
    fn spend(&mut self, n: u64) -> bool {
        self.work = self.work.saturating_add(n);
        if self.work > self.budget.work {
            self.stopped = true;
            false
        } else {
            true
        }
    }
    /// Compare ranks by bonds kept, then cost: the reaction mapper's finer
    /// preferences, fewest changed atoms first, do not count.
    fn ranked(&self, score: Score) -> Score {
        if self.ties.is_some() {
            Score {
                heavy_adjacency: score.heavy_adjacency,
                adjacency: score.adjacency,
                ..Score::default()
            }
        } else {
            score
        }
    }
    fn pair_cost(&self, s: usize, t: usize) -> u64 {
        self.ties
            .as_ref()
            .and_then(|costs| costs.get(s)?.get(t).copied())
            .unwrap_or(0)
    }
    /// The fewest hydrogen, charge and radical changes any completion that
    /// can still match the best map makes: those of the pairs made so far,
    /// plus the cheapest pairs the atoms still to pair could take. When the
    /// best map's bonds can be matched only by keeping every open bond, an
    /// atom bonded to a paired one must take a free target bonded to its
    /// partner. `None` when no such target is left, so nothing can match.
    fn least_changes(&mut self, upper: &Score, every_open_bond: bool) -> Option<u64> {
        let (source, target) = (self.source, self.target);
        let pair = |a: usize, b: usize| -> Option<u64> {
            Some(delta(source.atoms.get(a)?, target.atoms.get(b)?))
        };
        let made: u64 = self.map.iter().filter_map(|(a, b)| pair(*a, *b)).sum();
        let tight = every_open_bond
            && (upper.heavy_adjacency, upper.adjacency)
                == (self.best_score.heavy_adjacency, self.best_score.adjacency);
        let (mut forced, mut count, mut rest) = (0, 0, Vec::new());
        let undecided: Vec<usize> = (0..source.atoms.len())
            .filter(|s| !self.decided.contains(s))
            .collect();
        for s in undecided {
            let partners: Vec<usize> = self
                .next
                .get(s)
                .into_iter()
                .flatten()
                .filter_map(|n| self.map.get(n).copied())
                .collect();
            if !tight || partners.is_empty() {
                rest.push(self.least.get(s).copied().unwrap_or(0));
                continue;
            }
            let scan = self.domains.get(s).map_or(0, Vec::len) * partners.len();
            if !self.spend(scan as u64) {
                return None;
            }
            let domain = self.domains.get(s).map_or(&[][..], Vec::as_slice);
            forced += domain
                .iter()
                .filter(|t| {
                    !self.used.contains(t)
                        && partners
                            .iter()
                            .all(|p| target.edges.contains_key(&edge(**t, *p)))
                })
                .filter_map(|t| pair(s, *t))
                .min()?;
            count += 1;
        }
        rest.sort_unstable();
        let free = (self.k - self.map.len()).saturating_sub(count);
        Some(made + forced + rest.into_iter().take(free).sum::<u64>())
    }
    fn signature(map: &HashMap<usize, usize>) -> Vec<(usize, usize)> {
        let mut pairs: Vec<_> = map.iter().map(|(a, b)| (*a, *b)).collect();
        pairs.sort_unstable();
        pairs
    }
    fn visit(&mut self) {
        if self.stopped {
            return;
        }
        self.states += 1;
        if self.states > self.budget.states {
            self.stopped = true;
            return;
        }
        if self.map.len() == self.k {
            if !self.spend(self.score_work) {
                return;
            }
            let mut resonance_work = 0;
            let value = self.ranked(score(
                self.source,
                self.target,
                &self.map,
                self.cycle_possible,
                &mut resonance_work,
            ));
            if !self.spend(resonance_work) {
                return;
            }
            if self.ties.is_some() {
                if (value, Reverse(self.cost)) > (self.best_score, Reverse(self.best_cost)) {
                    self.best_score = value;
                    self.best_cost = self.cost;
                    self.best = self.map.clone();
                }
            } else if value > self.best_score {
                self.best_score = value;
                self.best = self.map.clone();
                self.multiple = false;
            } else if value == self.best_score && self.map != self.best {
                self.multiple = true;
                if Self::signature(&self.map) < Self::signature(&self.best) {
                    self.best = self.map.clone();
                }
            }
            return;
        }
        if !self.spend(
            (self.source.atoms.len()
                + self.target.atoms.len()
                + self.source.edges.len()
                + 2 * self.target.edges.len()
                + 1) as u64,
        ) {
            return;
        }
        // Optimistic cardinality bound. Ignoring map compatibility cannot
        // remove a feasible mapping; exact K was computed before search.
        let mut sources = BTreeMap::<(&str, u32), usize>::new();
        let mut targets = BTreeMap::<(&str, u32), usize>::new();
        for (i, a) in self
            .source
            .atoms
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.decided.contains(i))
        {
            *sources.entry((&a.element, a.isotope)).or_default() += 1;
            let _ = i;
        }
        for (_, a) in self
            .target
            .atoms
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.used.contains(i))
        {
            *targets.entry((&a.element, a.isotope)).or_default() += 1;
        }
        let capacity: usize = sources
            .iter()
            .map(|(key, n)| (*n).min(targets.get(key).copied().unwrap_or(0)))
            .sum();
        if self.map.len() + capacity < self.k {
            return;
        }
        // Each unresolved source edge can contribute at most one target edge.
        // Costs optimistically remain zero, so pruning is safe even for atoms
        // that change charge, hydrogens, degree, ring membership or bond order.
        let mut upper = Score::default();
        let (mut open, mut heavy_open) = (0_u32, 0_u32);
        for (&(a, b), &order) in &self.source.edges {
            if let Some((x, y)) = self.map.get(&a).zip(self.map.get(&b)) {
                if let Some(other) = self.target.kept(*x, *y, &order) {
                    upper.adjacency += 1;
                    upper.heavy_adjacency += u32::from(self.source.heavy(a, b));
                    upper.unchanged_bonds += u32::from(same_bond(&order, other, &self.map, None));
                }
            } else if (!self.decided.contains(&a) || self.map.contains_key(&a))
                && (!self.decided.contains(&b) || self.map.contains_key(&b))
            {
                open += 1;
                heavy_open += u32::from(self.source.heavy(a, b));
            }
        }
        let available: Vec<_> = self
            .target
            .edges
            .keys()
            .filter(|(a, b)| !self.used.contains(a) || !self.used.contains(b))
            .collect();
        let heavy_available = available
            .iter()
            .filter(|&&(a, b)| self.target.heavy(*a, *b))
            .count() as u32;
        upper.heavy_adjacency += heavy_open.min(heavy_available);
        upper.adjacency += open.min(available.len() as u32);
        upper.unchanged_bonds += open.min(available.len() as u32);
        if self.ties.is_none() {
            let Some(changes) = self.least_changes(&upper, open as usize <= available.len()) else {
                return;
            };
            upper.property_delta = changes;
            // At this adjacency bound a cycle needs a sigma bond edit, or
            // two hydrogen-count changes for an undrawn H in flight.
            upper.six_center_cycle = self.cycle_possible
                && self.source.edges.len() + self.target.edges.len() - 2 * upper.adjacency as usize
                    <= 6
                && ((upper.adjacency as usize)
                    < self.source.edges.len().max(self.target.edges.len())
                    || changes >= 2);
        }
        let upper = self.ranked(upper);
        // Costs are never negative, so the cost so far bounds any completion.
        let tied = if self.ties.is_some() {
            self.cost >= self.best_cost
        } else {
            self.multiple
        };
        if upper < self.best_score || (upper == self.best_score && tied) {
            return;
        }
        let mut chosen = None;
        for s in 0..self.source.atoms.len() {
            if self.decided.contains(&s) {
                continue;
            }
            if !self.spend(
                (self.domains.get(s).map_or(0, Vec::len) + 2 * self.source.edges.len() + 1) as u64,
            ) {
                return;
            }
            let choices = self
                .domains
                .get(s)
                .into_iter()
                .flatten()
                .filter(|t| !self.used.contains(t))
                .count();
            let adjacent = self
                .source
                .edges
                .keys()
                .filter(|(a, b)| {
                    (*a == s && self.map.contains_key(b)) || (*b == s && self.map.contains_key(a))
                })
                .count();
            let id = self.source.atoms.get(s).map_or(0, |a| a.id);
            let key = (
                Reverse(adjacent),
                choices,
                Reverse(self.source.degree(s)),
                id,
            );
            if chosen.as_ref().is_none_or(|(_, old)| key < *old) {
                chosen = Some((s, key));
            }
        }
        let Some((s, _)) = chosen else {
            return;
        };
        if !self.spend(self.domains.get(s).map_or(0, Vec::len) as u64) {
            return;
        }
        let mut candidates: Vec<_> = self
            .domains
            .get(s)
            .into_iter()
            .flatten()
            .copied()
            .filter(|t| !self.used.contains(t))
            .collect();
        let sorting = candidates.len()
            * (self.source.edges.len() + 4 + usize::BITS as usize
                - candidates.len().max(1).leading_zeros() as usize);
        if !self.spend(sorting as u64) {
            return;
        }
        candidates.sort_by_cached_key(|t| {
            let (mut adjacency, mut bonds) = (0, 0);
            for (&(a, b), &order) in &self.source.edges {
                let neighbor = if a == s {
                    b
                } else if b == s {
                    a
                } else {
                    continue;
                };
                if let Some(other) = self
                    .map
                    .get(&neighbor)
                    .and_then(|mapped| self.target.kept(*t, *mapped, &order))
                {
                    adjacency += 1;
                    bonds += u32::from(same_bond(&order, other, &self.map, Some((s, *t))));
                }
            }
            let delta = self
                .source
                .atoms
                .get(s)
                .zip(self.target.atoms.get(*t))
                .map_or(u64::MAX, |(a, b)| delta(a, b));
            (
                Reverse(adjacency),
                delta,
                Reverse(bonds),
                self.pair_cost(s, *t),
                self.target.atoms.get(*t).map_or(0, |a| a.id),
            )
        });
        self.decided.insert(s);
        for t in candidates {
            let cost = self.pair_cost(s, t);
            self.map.insert(s, t);
            self.used.insert(t);
            self.cost += cost;
            self.visit();
            self.cost -= cost;
            self.map.remove(&s);
            self.used.remove(&t);
            if self.stopped {
                break;
            }
        }
        // Leaving an atom unmatched is legal, including omitted coproducts.
        if !self.stopped {
            self.visit();
        }
        self.decided.remove(&s);
    }
}

/// Each source atom's possible targets: the same element and isotope, and
/// no other atom map.
fn domains(source: &Graph, target: &Graph) -> Vec<Vec<usize>> {
    source
        .atoms
        .iter()
        .map(|a| {
            target
                .atoms
                .iter()
                .enumerate()
                .filter(|(_, b)| can_pair(a, b))
                .map(|(i, _)| i)
                .collect()
        })
        .collect()
}

/// Searches for the best correspondence that pairs as many atoms as their
/// elements allow, `seeds` fixed, from `work` already charged.
fn run<'a>(
    source: &'a Graph,
    target: &'a Graph,
    domains: Vec<Vec<usize>>,
    seeds: HashMap<usize, usize>,
    budget: Budget,
    mut work: u64,
    ties: Option<Vec<Vec<u64>>>,
) -> Result<Search<'a>, String> {
    let used: HashSet<_> = seeds.values().copied().collect();
    let mut maximum = HashMap::new();
    for s in 0..source.atoms.len() {
        if !seeds.contains_key(&s) {
            charge(&mut work, budget, 1)?;
            augment(
                s,
                &domains,
                &used,
                &mut HashSet::new(),
                &mut maximum,
                &mut work,
                budget,
            )?;
        }
    }
    let mut incumbent = seeds.clone();
    incumbent.extend(maximum.into_iter().map(|(t, s)| (s, t)));
    let k = incumbent.len();
    // A feasible unchanged correspondence already wins both primary criteria.
    // This inexpensive witness also covers a large spectator drawn on both
    // sides in the same order. A corrective seed can invalidate the witness.
    let unchanged = ties.is_none()
        && source.edges == target.edges
        && source.atoms.len() == target.atoms.len()
        && seeds.iter().all(|(s, t)| s == t)
        && source
            .atoms
            .iter()
            .zip(&target.atoms)
            .all(|(a, b)| can_pair(a, b) && delta(a, b) == 0);
    if unchanged {
        // The identity signature is the lexicographically first optimal map.
        // Continue searching so a second optimum still sets multiple_best.
        incumbent = (0..k).map(|i| (i, i)).collect();
    }
    let cycle_possible =
        ties.is_none() && !unchanged && six_center_cycle::possible(source, target, k);
    let edges = (source.edges.len() + target.edges.len()) as u64;
    let count = k as u64;
    let score_work =
        edges * (count + 1) + count * 4 + if cycle_possible { edges + count } else { 0 };
    charge(&mut work, budget, score_work)?;
    let least = domains
        .iter()
        .zip(&source.atoms)
        .map(|(domain, a)| {
            domain
                .iter()
                .filter_map(|t| Some(delta(a, target.atoms.get(*t)?)))
                .min()
                .unwrap_or(0)
        })
        .collect();
    let mut next = vec![Vec::new(); source.atoms.len()];
    for &(a, b) in source.edges.keys() {
        for (x, y) in [(a, b), (b, a)] {
            if let Some(list) = next.get_mut(x) {
                list.push(y);
            }
        }
    }
    let mut resonance_work = 0;
    let best_score = score(
        source,
        target,
        &incumbent,
        cycle_possible,
        &mut resonance_work,
    );
    // A scored, feasible incumbent is available even when its resonance
    // checks have spent the last of the search budget.
    work = work.saturating_add(resonance_work);
    let mut search = Search {
        source,
        target,
        domains,
        least,
        next,
        k,
        cycle_possible,
        score_work,
        map: seeds.clone(),
        used,
        decided: seeds.keys().copied().collect(),
        best: incumbent.clone(),
        best_score,
        multiple: false,
        cost: 0,
        best_cost: 0,
        ties,
        states: 0,
        work,
        budget,
        stopped: work > budget.work,
    };
    search.best_score = search.ranked(search.best_score);
    search.best_cost = incumbent
        .iter()
        .map(|(s, t)| search.pair_cost(*s, *t))
        .sum();
    search.visit();
    Ok(search)
}

/// Compare's correspondence between two drawings of a molecule.
#[derive(Debug)]
pub(crate) struct Outcome {
    /// (left id, right id), sorted.
    pub(crate) pairs: Vec<(u64, u64)>,
    /// Heavy-atom bonds kept, of the same order and ring membership.
    pub(crate) kept: u32,
    /// All bonds kept so, those to drawn hydrogens included.
    pub(crate) bonds: u32,
    /// False when the budget ran out: `kept` is then only what was found.
    pub(crate) complete: bool,
    pub(crate) work: u64,
}

/// Pairs the atoms of two [`Graph::compared`] graphs, as many as their
/// elements allow, keeping the most heavy-atom bonds of the same order and
/// ring membership. Equally good correspondences go to the lowest total
/// `cost` of (left id, right id), then to the first the search finds, which
/// tries cheaper atoms first. Reaction mapping's own policy is untouched.
pub(crate) fn correspond(
    left: &Graph,
    right: &Graph,
    budget: Budget,
    cost: impl Fn(u64, u64) -> u64,
) -> Outcome {
    let swapped = left.atoms.len() > right.atoms.len();
    let (source, target) = if swapped {
        (right, left)
    } else {
        (left, right)
    };
    let work = (2 * source.atoms.len() * target.atoms.len()) as u64;
    let unfinished = Outcome {
        pairs: Vec::new(),
        kept: 0,
        bonds: 0,
        complete: false,
        work: budget.work,
    };
    if work > budget.work {
        return unfinished;
    }
    let ties = source
        .atoms
        .iter()
        .map(|a| {
            target
                .atoms
                .iter()
                .map(|b| {
                    if swapped {
                        cost(b.id, a.id)
                    } else {
                        cost(a.id, b.id)
                    }
                })
                .collect()
        })
        .collect();
    let domains = domains(source, target);
    let Ok(search) = run(
        source,
        target,
        domains,
        HashMap::new(),
        budget,
        work,
        Some(ties),
    ) else {
        return unfinished;
    };
    let mut pairs: Vec<(u64, u64)> = Search::signature(&search.best)
        .into_iter()
        .filter_map(|(s, t)| {
            let (a, b) = (source.atoms.get(s)?.id, target.atoms.get(t)?.id);
            Some(if swapped { (b, a) } else { (a, b) })
        })
        .collect();
    pairs.sort_unstable();
    Outcome {
        pairs,
        kept: search.best_score.heavy_adjacency,
        bonds: search.best_score.adjacency,
        complete: !search.stopped,
        work: search.work.min(budget.work),
    }
}

/// Complete a map around every existing number, including automatic assignments.
pub fn propose(doc: &Document, arrow: u64, budget: Budget) -> Result<Proposal, String> {
    solve(doc, arrow, budget, None).map_err(|error| error.to_string())
}

/// Re-solve one step around its authored/imported numbers and any additional
/// (reactant ID, product ID) pins. Only accepting the proposal installs them.
/// A number pinned on just one side is kept there; matching pinned numbers
/// on both sides fix the correspondence. Old native files have no pins.
/// Neighboring atoms follow their existing pairs outward from the step. In a
/// closed loop an automatic pair can change where the two renumberings meet.
pub fn remap(
    doc: &Document,
    arrow: u64,
    pins: &[(u64, u64)],
    budget: Budget,
) -> Result<Proposal, super::RemapError> {
    remap_replacing_imported(doc, arrow, pins, &[], budget)
}

/// Retry a corrective pin after the user confirms the listed imported numbers.
/// Unrelated imports and all user pins remain hard constraints.
pub fn remap_replacing_imported(
    doc: &Document,
    arrow: u64,
    pins: &[(u64, u64)],
    confirmed: &[u32],
    budget: Budget,
) -> Result<Proposal, super::RemapError> {
    solve(doc, arrow, budget, Some((pins, confirmed)))
}

type PinRequest<'a> = (&'a [(u64, u64)], &'a [u32]);

fn solve(
    original: &Document,
    arrow: u64,
    budget: Budget,
    pins: Option<PinRequest<'_>>,
) -> Result<Proposal, super::RemapError> {
    if budget.work == 0 {
        return Err(budget_error().into());
    }
    let mut work = 0;
    charge(
        &mut work,
        budget,
        (original.atoms.len() + original.bonds.len() + original.reactions.len() + 1) as u64,
    )?;
    original.validate()?;
    let r = reaction(original, arrow)?;
    if !r.ready() {
        return Err("Assign reactants and products first".into());
    }
    if r.reactants
        .iter()
        .chain(&r.products)
        .any(|p| p.coefficient != 1)
    {
        return Err(
            "Auto-map needs one drawn molecule per participant; expand coefficients first".into(),
        );
    }
    let left_ids = ids(r, Role::Reactant);
    let right_ids = ids(r, Role::Product);
    if left_ids.len() > 128 || right_ids.len() > 128 {
        return Err("Auto-map supports at most 128 explicit atoms per reaction side; map this reaction manually".into());
    }
    let working = pins
        .map(|(pairs, confirmed)| {
            super::remapping::prepare(original, arrow, &left_ids, &right_ids, pairs, confirmed)
        })
        .transpose()?;
    let doc = working.as_ref().map_or(original, |w| &w.doc);
    let left_maps = unique(doc, &left_ids)?;
    let right_maps = unique(doc, &right_ids)?;
    // Both maps are ordered by number, preserving the first shared conflict.
    let right_mapped_ids: Vec<_> = right_maps.values().copied().collect();
    if let Some((number, _, _)) = cross_side_conflict(doc, &left_maps, &right_mapped_ids) {
        return Err(format!(
            "Atom map {number} has different elements or isotopes across the reaction"
        )
        .into());
    }
    let participant_ids: HashSet<_> = left_ids.iter().chain(&right_ids).copied().collect();
    let bond_count = doc
        .bonds
        .iter()
        .filter(|b| participant_ids.contains(&b.a) && participant_ids.contains(&b.b))
        .count();
    if bond_count > 768 {
        return Err("Auto-map exceeds the 768-bond input limit; map this reaction manually".into());
    }
    charge(
        &mut work,
        budget,
        (2 * (doc.atoms.len() + doc.bonds.len()) + left_ids.len() + right_ids.len()) as u64,
    )?;
    let left = Graph::build(doc, &left_ids, false)?;
    let right = Graph::build(doc, &right_ids, false)?;
    if left.edges.len() + right.edges.len() > 768 {
        return Err(
            "Auto-map exceeds the 768-bond search limit; map this reaction manually".into(),
        );
    }
    let swapped = left.atoms.len() > right.atoms.len();
    let (source, target) = if swapped {
        (&right, &left)
    } else {
        (&left, &right)
    };
    charge(
        &mut work,
        budget,
        (2 * source.atoms.len() * target.atoms.len()) as u64,
    )?;
    let domains = domains(source, target);
    if domains.iter().map(Vec::len).sum::<usize>() > 16_384 {
        return Err(
            "Auto-map exceeds the candidate limit; add manual atom-map anchors first".into(),
        );
    }
    let mut seeds = HashMap::new();
    for (s, a) in source.atoms.iter().enumerate().filter(|(_, a)| a.map != 0) {
        if let Some(t) = target.atoms.iter().position(|b| b.map == a.map) {
            seeds.insert(s, t);
        }
    }
    let search = run(source, target, domains, seeds, budget, work, None)?;
    let mut pairs = Vec::new();
    let mut assignments = Vec::new();
    let mut numbers: HashSet<_> = doc.atoms.iter().map(|a| a.map_num).collect();
    let mut next = 1;
    for (s, t) in Search::signature(&search.best) {
        let a = source.atoms.get(s).ok_or("Missing mapping source")?;
        let b = target.atoms.get(t).ok_or("Missing mapping target")?;
        let (reactant, product) = if swapped { (b.id, a.id) } else { (a.id, b.id) };
        let previous = pins
            .and_then(|_| original.atom(reactant))
            .map_or(0, |atom| atom.map_num);
        let number = if a.map != 0 {
            a.map
        } else if b.map != 0 {
            b.map
        } else if previous != 0 && numbers.insert(previous) {
            previous
        } else {
            while numbers.contains(&next) {
                next = next
                    .checked_add(1)
                    .filter(|n| *n <= MAX_MAP)
                    .ok_or("No atom map numbers are available")?;
            }
            numbers.insert(next);
            next
        };
        assignments.push((a.id, number));
        assignments.push((b.id, number));
        pairs.push((reactant, product));
    }
    pairs.sort_unstable();
    // A released automatic label can belong to an unmatched atom (for
    // instance when the coproduct is missing). Clear it on acceptance too.
    if pins.is_some() {
        let assigned: HashSet<_> = assignments.iter().map(|&(id, _)| id).collect();
        assignments.extend(
            left_ids
                .iter()
                .chain(&right_ids)
                .filter(|id| {
                    !assigned.contains(id)
                        && doc.atom(**id).is_some_and(|a| a.map_num == 0)
                        && original.atom(**id).is_some_and(|a| a.map_num != 0)
                })
                .map(|id| (*id, 0)),
        );
    }
    let origins = match &working {
        Some(plan) => plan.propagate(original, &mut assignments)?,
        None => Vec::new(),
    };
    let proposal = Proposal {
        source: snapshot(original),
        arrow,
        assignments,
        origins,
        pairs,
        unmatched_reactants: left.atoms.len() - search.k,
        unmatched_products: right.atoms.len() - search.k,
        complete: !search.stopped,
        multiple_best: search.multiple
            || (search.cycle_possible
                && six_center_cycle::needs_review(
                    source,
                    target,
                    &search.best,
                    &search.best_score,
                )),
        score: search.best_score,
        states: search.states,
    };
    // Shared intermediates can belong to several reaction steps. Inherited
    // labels must remain unique and compatible in every affected scope.
    proposal.apply(original, true)?;
    Ok(proposal)
}

#[cfg(test)]
mod tests;
