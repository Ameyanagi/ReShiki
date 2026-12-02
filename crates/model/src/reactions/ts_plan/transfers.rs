//! Re-solve hydrogen transfers around pinned pairs, and tell a guess from a
//! clear least-motion choice.
use super::{
    TsPlan, dihydrogen::site_ranks, least_motion, prepare, side_drawing, squared_distance,
};
use crate::document::{Atom, Document};
use std::collections::{BTreeMap, VecDeque};

/// Another assignment whose summed squared drawing distances stay within
/// this factor of the least-motion one (about 10% in distance) is as
/// plausible, so least motion only guessed.
const NEAR_TIE: f64 = 1.2;
/// Partial assignments explored before a large rearrangement counts as a guess.
const MAX_STEPS: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfers {
    /// Start-side (donor, acceptor) drawing IDs, pins first, one per hydrogen.
    pub moves: Vec<(u64, u64)>,
    /// A chemically different assignment of the unpinned hydrogens moves
    /// them about as little as the chosen one.
    pub ambiguous: bool,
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
/// index. `doc` must hold the plan's start atoms.
pub fn pin_transfers(
    doc: &Document,
    plan: &TsPlan,
    pins: &[(u64, u64)],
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
    let rest = least_motion(donors.clone(), acceptors.clone());
    let index = |sites: &[(&Atom, usize)], id| sites.iter().position(|(atom, _)| atom.id == id);
    let ambiguous = donors.len() > 1
        && acceptors.len() > 1
        && rest
            .iter()
            .map(|&(d, a)| index(&donors, d).zip(index(&acceptors, a)))
            .collect::<Option<Vec<_>>>()
            .is_none_or(|moves| Choice::new(doc, plan, &donors, &acceptors).guessed(&moves));
    Ok(Transfers {
        moves: pins.iter().copied().chain(rest).collect(),
        ambiguous,
    })
}

/// What tells two transfers apart chemically: the symmetry classes of donor
/// and acceptor, and the bonds between them.
type Class = (u32, u32, usize);

/// Every way to give the donors' hydrogens to the acceptors, searched for
/// one about as short as the chosen one but chemically different.
struct Choice {
    /// Per donor: its hydrogen count, and the cost and class of each acceptor.
    donors: Vec<(usize, Vec<(f64, Class)>)>,
    /// Hydrogens each acceptor still takes.
    room: Vec<usize>,
    limit: f64,
    chosen: Vec<Class>,
    picked: Vec<(Class, usize)>,
    steps: usize,
}

impl Choice {
    fn new(
        doc: &Document,
        plan: &TsPlan,
        donors: &[(&Atom, usize)],
        acceptors: &[(&Atom, usize)],
    ) -> Self {
        // Without symmetry classes every atom is its own class, so more
        // choices count as different.
        let ranks = side_drawing(doc, &plan.start_atoms)
            .and_then(|part| prepare(&part))
            .and_then(|prepared| site_ranks(&prepared))
            .unwrap_or_default();
        let rank = |atom: &Atom| {
            ranks
                .get(&atom.id)
                .copied()
                .unwrap_or(u32::MAX - atom.map_num)
        };
        let bonds = bond_counts(doc, &plan.start_atoms);
        Self {
            donors: donors
                .iter()
                .map(|&(d, count)| {
                    let path = bonds(d.id);
                    let cells = acceptors
                        .iter()
                        .map(|&(a, _)| {
                            let apart = path.get(&a.id).copied().unwrap_or(usize::MAX);
                            (squared_distance(d, a), (rank(d), rank(a), apart))
                        })
                        .collect();
                    (count, cells)
                })
                .collect(),
            room: acceptors.iter().map(|&(_, count)| count).collect(),
            limit: 0.,
            chosen: Vec::new(),
            picked: Vec::new(),
            steps: 0,
        }
    }

    /// Whether another assignment, about as short, moves the hydrogens
    /// between chemically different atoms. `moves` index into the donors
    /// and acceptors given to `new`.
    fn guessed(mut self, moves: &[(usize, usize)]) -> bool {
        let mut total = 0.;
        for &(d, a) in moves {
            let Some(&(cost, class)) = self.donors.get(d).and_then(|(_, cells)| cells.get(a))
            else {
                return true;
            };
            total += cost;
            self.chosen.push(class);
        }
        self.chosen.sort_unstable();
        self.limit = total * NEAR_TIE + 1e-6;
        let first = self.donors.first().map_or(0, |&(count, _)| count);
        self.walk(0, 0, first, 0.)
    }

    /// Give donor `donor` its remaining `left` hydrogens from acceptor
    /// `acceptor` onward, then the next donors.
    fn walk(&mut self, donor: usize, acceptor: usize, left: usize, spent: f64) -> bool {
        if spent > self.limit {
            return false;
        }
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return true;
        }
        if left == 0 {
            let next = donor + 1;
            return match self.donors.get(next) {
                Some(&(count, _)) => self.walk(next, 0, count, spent),
                None => self.signature() != self.chosen,
            };
        }
        let cell = self
            .donors
            .get(donor)
            .and_then(|(_, cells)| cells.get(acceptor))
            .copied();
        let (Some((cost, class)), Some(&room)) = (cell, self.room.get(acceptor)) else {
            return false;
        };
        for count in (0..=left.min(room)).rev() {
            self.take(acceptor, count, class);
            let found = self.walk(
                donor,
                acceptor + 1,
                left - count,
                spent + count as f64 * cost,
            );
            self.give_back(acceptor, count);
            if found {
                return true;
            }
        }
        false
    }

    fn take(&mut self, acceptor: usize, count: usize, class: Class) {
        if let Some(room) = self.room.get_mut(acceptor) {
            *room -= count;
        }
        self.picked.push((class, count));
    }

    fn give_back(&mut self, acceptor: usize, count: usize) {
        if let Some(room) = self.room.get_mut(acceptor) {
            *room += count;
        }
        self.picked.pop();
    }

    fn signature(&self) -> Vec<Class> {
        let mut classes: Vec<_> = self
            .picked
            .iter()
            .flat_map(|&(class, count)| std::iter::repeat_n(class, count))
            .collect();
        classes.sort_unstable();
        classes
    }
}

/// Bonds between `atoms` on the shortest path from each one.
fn bond_counts(doc: &Document, atoms: &[u64]) -> impl Fn(u64) -> BTreeMap<u64, usize> {
    let mut neighbours = BTreeMap::<u64, Vec<u64>>::new();
    for bond in &doc.bonds {
        if atoms.contains(&bond.a) && atoms.contains(&bond.b) {
            neighbours.entry(bond.a).or_default().push(bond.b);
            neighbours.entry(bond.b).or_default().push(bond.a);
        }
    }
    move |start| {
        let mut seen = BTreeMap::from([(start, 0)]);
        let mut queue = VecDeque::from([(start, 0)]);
        while let Some((id, bonds)) = queue.pop_front() {
            for &other in neighbours.get(&id).into_iter().flatten() {
                if let std::collections::btree_map::Entry::Vacant(entry) = seen.entry(other) {
                    entry.insert(bonds + 1);
                    queue.push_back((other, bonds + 1));
                }
            }
        }
        seen
    }
}
