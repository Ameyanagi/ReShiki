//! Resolve hydrogen transfers with the current atom map and pins.
use crate::document::Document;
use crate::reactions::ts_plan::{self, Ambiguity, PinRefusal, Side, TsPlan};

pub fn sides(doc: &Document, arrow: u64) -> [Vec<u64>; 2] {
    crate::reaction_mapping::reaction(doc, arrow).map_or_else(
        |_| Default::default(),
        |reaction| {
            [&reaction.reactants, &reaction.products].map(|participants| {
                participants
                    .iter()
                    .flat_map(|participant| participant.atoms.iter().copied())
                    .collect()
            })
        },
    )
}

/// One hydrogen pinned to go from a donor to an acceptor, by the atoms
/// clicked on both sides. A pin holds only while the atom map still pairs
/// each reactant atom with the same product atom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct HydrogenPin {
    pub donor: u64,
    donor_product: u64,
    pub acceptor: u64,
    acceptor_product: u64,
}

impl HydrogenPin {
    /// From a donor and an acceptor clicked on either side.
    pub fn new(doc: &Document, arrow: u64, donor: u64, acceptor: u64) -> Option<Self> {
        let [left, right] = sides(doc, arrow);
        let number = |id| doc.atom(id).map(|atom| atom.map_num).filter(|&n| n != 0);
        let on = |side: &[u64], id| {
            let wanted = number(id)?;
            side.iter()
                .copied()
                .find(|&other| number(other) == Some(wanted))
        };
        Some(Self {
            donor: on(&left, donor)?,
            donor_product: on(&right, donor)?,
            acceptor: on(&left, acceptor)?,
            acceptor_product: on(&right, acceptor)?,
        })
    }

    /// Both ends still map to the atoms pinned.
    fn holds(&self, doc: &Document) -> bool {
        let number = |id| doc.atom(id).map(|atom| atom.map_num).filter(|&n| n != 0);
        number(self.donor).is_some_and(|n| number(self.donor_product) == Some(n))
            && number(self.acceptor).is_some_and(|n| number(self.acceptor_product) == Some(n))
    }
}

/// Why a hydrogen pin was refused or dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinProblem {
    Fit(PinRefusal),
    /// A heavy-atom pin changed which atoms the pin's ends pair with.
    MapChanged,
}

/// Fix the pinned hydrogen transfers in `plan` and re-solve the rest by
/// least motion. A refusal is in the arrow direction.
pub fn pin_hydrogens(
    doc: &Document,
    arrow: u64,
    plan: &mut TsPlan,
    pins: &[HydrogenPin],
) -> Result<Option<Ambiguity>, (usize, PinProblem)> {
    // A search from the products runs the arrow backwards: a hydrogen given
    // by D to A is given back by A's product atom to D's.
    let backwards = plan.start == Side::Product;
    let start = pins
        .iter()
        .enumerate()
        .map(|(index, pin)| {
            if !pin.holds(doc) {
                Err((index, PinProblem::MapChanged))
            } else if backwards {
                Ok((pin.acceptor_product, pin.donor_product))
            } else {
                Ok((pin.donor, pin.acceptor))
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let transfers =
        ts_plan::pin_transfers(doc, arrow, plan, &start).map_err(|(index, refusal)| {
            (
                index,
                PinProblem::Fit(PinRefusal {
                    donor: refusal.donor != backwards,
                    ..refusal
                }),
            )
        })?;
    plan.hydrogen_moves = transfers.moves;
    Ok(transfers.ambiguous)
}

/// Apply the hydrogen pins that still hold and drop the rest. Returns
/// whether the unpinned transfers are a guess, and why a pin was dropped.
pub fn solve_hydrogens(
    doc: &Document,
    arrow: u64,
    plan: &mut TsPlan,
    pins: &mut Vec<HydrogenPin>,
) -> (Option<Ambiguity>, Option<PinProblem>) {
    let mut dropped = None;
    loop {
        match pin_hydrogens(doc, arrow, plan, pins) {
            Ok(ambiguous) => return (ambiguous, dropped),
            Err((index, problem)) => {
                pins.remove(index);
                dropped = Some(problem);
            }
        }
    }
}
