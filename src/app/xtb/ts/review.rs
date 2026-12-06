//! Review reaction participants, atom correspondence and electronic state before xTB.
use super::super::{
    Action as XtbAction, CalcTask, Page, available,
    tone::{Tone, line},
};
use super::{Action as TsAction, Retry, energy::Species, scheme};
use crate::app::reaction_mapping::{Preview, calculate, with_roles};
use crate::app::xtb::level::Use;
use crate::app::{App, InspectorTab, Message};
use crate::canvas::{BondChangeKind, BondChangeMark, HydrogenChip, HydrogenTone, MapChip};
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::{Element, Task};
use reshiki::document::{Document, MapOrigin};
use reshiki::reaction_mapping::{Budget, Proposal, RemapError, remap_replacing_imported};
use reshiki::reactions::{
    self,
    ts_plan::{self, Ambiguity, MapReview, PinRefusal, Side, TsPlan, TsPlanError},
};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

pub(super) mod species;
mod view;

pub(super) const ENDPOINT_WARNING: &str =
    "An endpoint looks like a transition-state drawing. Assign reactants and products.";

pub(in crate::app::xtb) struct EndpointWarning {
    at: (u64, u64),
    title: &'static str,
    reason: String,
    cycle: Option<u64>,
}

pub(super) const ENCOUNTER_LINE: &str =
    "Optimizes each reactant, then adds their encounter complex to the drawing as a 3D model";
pub(super) const SHAPE_NOTE: &str = "Transition-state search handles 1→1, 1→2, 2→1 and 2→2 reactions. Reaction energy works for any stoichiometry.";
/// A map that keeps every bond, as an identity map of a degenerate
/// rearrangement does. Pinning one pair usually finds the reaction.
pub(super) const NO_CHANGE_NOTE: &str = "No bond changes. Pick one pair. ReShiki matches the rest.";
/// Why "Orbitals along the path" waits when the map forms no bond.
pub(super) const SCAN_NO_FORMING: &str = "No bond forms in this map, so there is no path to follow";
/// Two different hydrogen transfers fit the drawing about equally well.
pub(super) const HYDROGEN_CHOICE_NOTE: &str =
    "Two ways fit. Click the amber H, then the atom that gets it.";
pub(super) const TOO_MANY_ROUTES_NOTE: &str = "Too many ways to check. Pin the H that moves.";
const MAP_CHANGED_NOTE: &str = "The atom map changed, so an H pin was removed.";
const PIN_UNFIT_NOTE: &str = "An H pin no longer fits, so it was removed.";
static NEXT_SHEET: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    TransitionState,
    Energy,
}

#[derive(Clone, Debug)]
pub(crate) enum Action {
    Ready(u64, Result<Arc<Proposal>, String>),
    /// A reactant or product atom clicked in the review pictures.
    Pin(u64),
    /// A moving-hydrogen chip clicked: its donor atom, or `None` for H₂
    /// and mapped hydrogens, which have nothing to choose.
    PinHydrogen(Option<u64>),
    /// An H pin's remove button: its index.
    UnpinHydrogen(usize),
    /// A route button: pin one H from this donor to this acceptor, by
    /// reactant atoms.
    PinTransfer(u64, u64),
    Remapped(u64, u64, Result<Arc<Proposal>, RemapError>),
    ReplaceImported,
    KeepImported,
    Charge(usize, String),
    Unpaired(usize, String),
    EditSpecies,
    Advanced,
    PathPoints(String),
    Accept,
    /// Run a Woodward–Hoffmann forming-bond scan with this map instead of a search.
    Scan,
    EditMap,
    SkipBarrier,
    Cancel,
}

#[derive(Clone)]
enum Mapping {
    Drawing,
    Finding,
    Proposed(Arc<Proposal>),
    Failed(String),
}

impl Mapping {
    fn proposal(&self) -> Option<&Arc<Proposal>> {
        match self {
            Self::Proposed(proposal) => Some(proposal),
            _ => None,
        }
    }
}

struct Changes {
    bonds: String,
    action: String,
    marks: Vec<BondChangeMark>,
    /// "H moves: C2 → O1", "D moves: …", or empty.
    hydrogens: String,
    /// Hydrogens move: transfers, H₂ or mapped hydrogen atoms.
    moves_hydrogen: bool,
    /// Transfers in the arrow direction, one per hydrogen.
    transfers: Vec<Transfer>,
    /// H₂ hydrogens: their reactant atoms, and the map number of each atom
    /// that gets one.
    dihydrogen: Option<(Vec<u64>, Vec<u32>)>,
}

/// One hydrogen's move in the arrow direction, by map numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Transfer {
    from: u32,
    to: u32,
    /// H, D or T.
    label: &'static str,
    /// A drawn, mapped hydrogen: its route is set by the map, not chosen here.
    fixed: bool,
}

fn isotope_label(isotope: u32) -> &'static str {
    match isotope {
        2 => "D",
        3 => "T",
        _ => "H",
    }
}

impl Changes {
    fn read(doc: &Document, arrow: u64, plan: Option<&TsPlan>) -> Result<Self, TsPlanError> {
        if let Some(plan) = plan {
            return Ok(Self::from_plan(doc, plan));
        }
        ts_plan::map_review(doc, arrow).map(|review| Self::new(doc, review, Side::Reactant))
    }

    fn new(doc: &Document, changes: MapReview, side: Side) -> Self {
        let mapped = |id| super::card::mapped_atom(doc, id, changes.dihydrogen.as_ref(), side);
        let atom_label = |id| {
            mapped(id).map_or_else(
                || "?".into(),
                |atom| {
                    if atom.element == "H" && doc.atom(id).is_none_or(|drawn| drawn.map_num == 0) {
                        atom.element
                    } else if atom.element == "H" {
                        // A mapped D or T reads the same in every line.
                        let isotope = doc.atom(id).map_or(0, |drawn| drawn.isotope);
                        format!("{}{}", isotope_label(isotope), atom.number)
                    } else {
                        format!("{}{}", atom.element, atom.number)
                    }
                },
            )
        };
        let bonds = |pairs: &[(u64, u64)]| {
            pairs
                .iter()
                .map(|&(a, b)| format!("{}–{}", atom_label(a), atom_label(b)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let is_hydrogen = |id| mapped(id).is_some_and(|atom| atom.element == "H");
        let mapped_hydrogens: BTreeSet<_> = changes
            .form
            .iter()
            .chain(&changes.break_)
            .flat_map(|&(a, b)| [a, b])
            .filter(|&id| is_hydrogen(id))
            .collect();
        let number = |id| mapped(id).map(|atom| atom.number);
        let mut transfers: Vec<_> = changes
            .hydrogen_moves
            .iter()
            .filter_map(|&(from, to)| {
                Some(Transfer {
                    from: number(from)?,
                    to: number(to)?,
                    label: "H",
                    fixed: false,
                })
            })
            .collect();
        let mut moves: Vec<((u64, u64), usize)> = Vec::new();
        for &pair in &changes.hydrogen_moves {
            match moves.iter_mut().find(|(seen, _)| *seen == pair) {
                Some((_, count)) => *count += 1,
                None => moves.push((pair, 1)),
            }
        }
        let mut summary: Vec<(&str, String)> = moves
            .iter()
            .map(|&((from, to), count)| {
                let times = if count > 1 {
                    format!(" ×{count}")
                } else {
                    String::new()
                };
                (
                    "H",
                    format!("{} → {}{times}", atom_label(from), atom_label(to)),
                )
            })
            .collect();
        // A drawn, mapped H, D or T that leaves one atom for another.
        let from_dihydrogen = |id| {
            changes.dihydrogen.as_ref().is_some_and(|mapping| {
                mapping
                    .assignments
                    .iter()
                    .any(|item| item.reactant_atom == id || item.product_atom == id)
            })
        };
        for &hydrogen in mapped_hydrogens.iter().filter(|&&id| !from_dihydrogen(id)) {
            let partner = |pairs: &[(u64, u64)]| {
                pairs
                    .iter()
                    .find_map(|&(a, b)| match (a == hydrogen, b == hydrogen) {
                        (true, _) => Some(b),
                        (_, true) => Some(a),
                        _ => None,
                    })
            };
            if let (Some(from), Some(to)) = (partner(&changes.break_), partner(&changes.form)) {
                let label = isotope_label(doc.atom(hydrogen).map_or(0, |atom| atom.isotope));
                summary.push((label, format!("{} → {}", atom_label(from), atom_label(to))));
                if let (Some(from), Some(to)) = (number(from), number(to)) {
                    transfers.push(Transfer {
                        from,
                        to,
                        label,
                        fixed: true,
                    });
                }
            }
        }
        let dihydrogen = changes.dihydrogen.as_ref().map(|mapping| {
            let sites: Vec<_> = mapping
                .assignments
                .iter()
                .map(|item| item.product_site)
                .collect();
            let molecules = mapping.assignments.len() / 2;
            summary.push((
                "H",
                format!(
                    "{}H₂ → {}",
                    if molecules > 1 {
                        molecules.to_string()
                    } else {
                        String::new()
                    },
                    sites
                        .iter()
                        .map(|&site| atom_label(site))
                        .collect::<Vec<_>>()
                        .join(" + ")
                ),
            ));
            (
                mapping
                    .assignments
                    .iter()
                    .map(|item| item.reactant_atom)
                    .collect(),
                sites
                    .iter()
                    .filter_map(|&site| Some(doc.atom(site)?.map_num))
                    .collect(),
            )
        });
        let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
        for (label, entry) in summary {
            match groups.iter_mut().find(|(seen, _)| *seen == label) {
                Some((_, entries)) => entries.push(entry),
                None => groups.push((label, vec![entry])),
            }
        }
        let hydrogens = groups
            .iter()
            .map(|(label, entries)| format!("{label} moves: {}", entries.join(", ")))
            .collect::<Vec<_>>()
            .join(" · ");
        let mut caption = Vec::new();
        let mut action = Vec::new();
        let mut marks = Vec::new();
        for (pairs, kind, verb, present) in [
            (&changes.form, BondChangeKind::Form, "form", "forms"),
            (&changes.break_, BondChangeKind::Break, "break", "breaks"),
        ] {
            if !pairs.is_empty() {
                let labels = bonds(pairs);
                caption.push(format!("{present} {labels}"));
                action.push(
                    if let Some(first) = pairs.first().filter(|_| pairs.len() > 2) {
                        format!(
                            "{verb} {} and {} more",
                            bonds(std::slice::from_ref(first)),
                            pairs.len() - 1
                        )
                    } else {
                        format!("{verb} {labels}")
                    },
                );
                marks.extend(pairs.iter().map(|&(a, b)| BondChangeMark {
                    kind,
                    atoms: [a, b],
                    highlighted: false,
                }));
            }
        }
        if action.is_empty() && !changes.hydrogen_moves.is_empty() {
            action.push("transfer hydrogen".into());
        }
        Self {
            bonds: caption.join(" · "),
            action: action.join(", "),
            marks,
            hydrogens,
            moves_hydrogen: !changes.hydrogen_moves.is_empty() || !mapped_hydrogens.is_empty(),
            transfers,
            dihydrogen,
        }
    }

    fn from_plan(doc: &Document, plan: &TsPlan) -> Self {
        let (form, break_, hydrogen_moves) = match plan.start {
            Side::Reactant => (
                plan.form.clone(),
                plan.break_.clone(),
                plan.hydrogen_moves.clone(),
            ),
            Side::Product => (
                plan.break_.clone(),
                plan.form.clone(),
                plan.hydrogen_moves.iter().map(|&(a, b)| (b, a)).collect(),
            ),
        };
        Self::new(
            doc,
            MapReview {
                form,
                break_,
                hydrogen_moves,
                dihydrogen: plan.dihydrogen.clone(),
            },
            plan.start,
        )
    }

    fn marks_for_side(&self, doc: &Document, side: Side, atoms: &[u64]) -> Vec<BondChangeMark> {
        let by_map: BTreeMap<_, _> = atoms
            .iter()
            .filter_map(|id| doc.atom(*id))
            .filter(|atom| atom.map_num != 0)
            .map(|atom| (atom.map_num, atom.id))
            .collect();
        let matched = |id| by_map.get(&doc.atom(id)?.map_num).copied();
        self.marks
            .iter()
            .filter_map(|mark| {
                Some(BondChangeMark {
                    kind: match (side, mark.kind) {
                        (Side::Reactant, kind) => kind,
                        (Side::Product, BondChangeKind::Form) => BondChangeKind::Break,
                        (Side::Product, BondChangeKind::Break) => BondChangeKind::Form,
                    },
                    atoms: [matched(mark.atoms[0])?, matched(mark.atoms[1])?],
                    ..*mark
                })
            })
            .collect()
    }
}

struct Picture {
    label: &'static str,
    preview: Preview,
    marks: Vec<BondChangeMark>,
    chips: Vec<MapChip>,
    hydrogens: Vec<HydrogenChip>,
}

/// A pending click: an atom whose partner comes next, or a hydrogen chip's
/// donor whose acceptor comes next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    Atom(u64),
    Hydrogen(u64),
}

/// Map pairs the user fixes in the sheet. Each change re-solves a detached
/// copy; nothing reaches the drawing until the run is accepted.
#[derive(Default)]
struct Pins {
    /// (reactant, product) pairs, oldest first.
    pairs: Vec<(u64, u64)>,
    /// User-pinned numbers in the drawing that were clicked off.
    released: Vec<u32>,
    /// Imported numbers the user agreed to replace.
    confirmed: Vec<u32>,
    /// Hydrogen transfers fixed by the user, one per hydrogen.
    hydrogens: Vec<HydrogenPin>,
    /// The first click of a pair being made.
    pick: Option<Pick>,
    /// The pair whose re-solve is pending, removed again if refused.
    added: Option<(u64, u64)>,
    refused: Option<(Vec<u64>, String)>,
    /// Imported numbers awaiting Replace or Cancel.
    confirm: Option<Vec<u32>>,
    seq: u64,
    busy: bool,
    /// The map the sheet opened with, restored when every pin is removed.
    original: Option<Mapping>,
    rings: Vec<(u64, bool)>,
}

/// What a barrier run from the sheet accepted: each reactant atom's product
/// partner, the hydrogen changes, and both sides' chemistry.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct MapKey {
    pairs: Vec<(u64, u64)>,
    transfers: Vec<(u64, u64)>,
    /// Pinned transfers differ from the same transfers chosen automatically.
    hydrogen_pins: Vec<HydrogenPin>,
    dihydrogen_sites: Vec<u64>,
    chemistry: [String; 2],
}

fn map_key(doc: &Document, arrow: u64, hydrogens: &[HydrogenPin]) -> Option<MapKey> {
    use sha2::{Digest, Sha256};
    let [left, right] = sides(doc, arrow);
    let partners: BTreeMap<u32, u64> = right
        .iter()
        .filter_map(|&id| Some((doc.atom(id).filter(|a| a.map_num != 0)?.map_num, id)))
        .collect();
    let mut pairs: Vec<_> = left
        .iter()
        .filter_map(|&id| {
            let number = doc.atom(id).filter(|a| a.map_num != 0)?.map_num;
            Some((id, *partners.get(&number)?))
        })
        .collect();
    if pairs.is_empty() {
        return None;
    }
    pairs.sort_unstable();
    // Each side in pair order, not map-number order, so renumbering the
    // same pairs keeps the key.
    let digest = |side: &[u64], paired: Vec<u64>| {
        let mut ids = paired;
        let mut rest: Vec<_> = side
            .iter()
            .filter(|id| !ids.contains(id))
            .copied()
            .collect();
        rest.sort_unstable();
        ids.extend(rest);
        format!(
            "{:x}",
            Sha256::digest(reshiki::science::baseline(doc, &ids))
        )
    };
    let chemistry = [
        digest(&left, pairs.iter().map(|p| p.0).collect()),
        digest(&right, pairs.iter().map(|p| p.1).collect()),
    ];
    let mut hydrogen_pins = hydrogens.to_vec();
    let (transfers, dihydrogen_sites) = current_plan(doc, arrow)
        .map(|mut plan| {
            solve_hydrogens(doc, arrow, &mut plan, &mut hydrogen_pins);
            // The two H from H₂ can swap, and their calculation-only IDs
            // can change. The receiving drawing sites identify the change.
            let mut sites: Vec<_> = plan
                .dihydrogen
                .into_iter()
                .flat_map(|mapping| mapping.assignments)
                .map(|assignment| assignment.product_site)
                .collect();
            sites.sort_unstable();
            // By drawing IDs, so renumbering the same map keeps the key.
            let mut transfers = plan.hydrogen_moves;
            transfers.sort_unstable();
            (transfers, sites)
        })
        .unwrap_or_default();
    hydrogen_pins.sort_unstable();
    Some(MapKey {
        pairs,
        transfers,
        hydrogen_pins,
        dihydrogen_sites,
        chemistry,
    })
}

#[derive(Debug, PartialEq)]
enum Notice<'a> {
    Confirm(String),
    Refused(&'a str),
    Hint(&'static str),
}

fn sides(doc: &Document, arrow: u64) -> [Vec<u64>; 2] {
    reshiki::reaction_mapping::reaction(doc, arrow).map_or_else(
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

/// Why two clicked atoms cannot be pinned together, shown at the pair.
fn refusal(doc: &Document, a: u64, b: u64, taken: bool) -> Option<String> {
    let (x, y) = (doc.atom(a)?, doc.atom(b)?);
    let name = |atom: &reshiki::document::Atom| match atom.isotope {
        0 => atom.element.clone(),
        mass => format!("{mass}{}", atom.element),
    };
    if x.element != y.element {
        Some(format!("{} → {}: different elements", x.element, y.element))
    } else if x.isotope != y.isotope {
        Some(format!("{} → {}: different isotopes", name(x), name(y)))
    } else if taken {
        Some("Already pinned. Click its chip to unpin.".into())
    } else {
        None
    }
}

/// One hydrogen pinned to go from a donor to an acceptor, by the atoms
/// clicked on both sides. A pin holds only while the atom map still pairs
/// each reactant atom with the same product atom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct HydrogenPin {
    donor: u64,
    donor_product: u64,
    acceptor: u64,
    acceptor_product: u64,
}

impl HydrogenPin {
    /// From a donor and an acceptor clicked on either side.
    fn new(doc: &Document, arrow: u64, donor: u64, acceptor: u64) -> Option<Self> {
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
enum PinProblem {
    Fit(PinRefusal),
    /// A heavy-atom pin changed which atoms the pin's ends pair with.
    MapChanged,
}

/// Fix the pinned hydrogen transfers in `plan` and re-solve the rest by
/// least motion. A refusal is in the arrow direction.
fn pin_hydrogens(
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
fn solve_hydrogens(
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

/// Run waits on this while least motion cannot settle the hydrogens.
fn hydrogen_note(ambiguity: Ambiguity) -> &'static str {
    match ambiguity {
        Ambiguity::NearTie => HYDROGEN_CHOICE_NOTE,
        Ambiguity::TooMany => TOO_MANY_ROUTES_NOTE,
    }
}

/// Why a hydrogen cannot go from `donor` to `acceptor`, shown at the pair.
fn transfer_refusal(doc: &Document, donor: u64, acceptor: u64, refusal: PinRefusal) -> String {
    let label = |id| {
        doc.atom(id).map_or_else(
            || "?".into(),
            |atom| format!("{}{}", atom.element, atom.map_num),
        )
    };
    let (d, a) = (label(donor), label(acceptor));
    let reason = match (refusal.donor, refusal.pinned) {
        (true, false) => format!("{d} keeps its H"),
        (true, true) => format!("{d} has no other H to give"),
        (false, false) => format!("{a} gains no H"),
        (false, true) => format!("{a} gains no other H"),
    };
    format!("{d} → {a}: {reason}")
}

pub(in crate::app::xtb) struct Dialog {
    id: u64,
    scheme: Option<(usize, Arc<Document>)>,
    detached_map: bool,
    at: (u64, u64),
    arrow: u64,
    mode: Mode,
    retry: Option<Retry>,
    explicit: bool,
    endpoint_warning: bool,
    energy_fallback: bool,
    barrier_note: Option<&'static str>,
    inferred: bool,
    unmapped_isotope_hydrogen: bool,
    ignored: Option<String>,
    target_stereo_note: Option<&'static str>,
    inputs: Vec<species::Input>,
    path_points: String,
    edit_species: bool,
    advanced: bool,
    task: CalcTask,
    free_energy: bool,
    mapping: Mapping,
    pictures: Option<[Picture; 2]>,
    changes: Result<Changes, TsPlanError>,
    plan: Result<TsPlan, TsPlanError>,
    pins: Pins,
    /// Different hydrogen transfers fit equally well; Run waits for a pin.
    hydrogen_choice: Option<Ambiguity>,
    /// "C1 → O4" for each H pin, in pin order, for its unpin button.
    pin_labels: Vec<String>,
    /// While an H choice waits: each (donor, acceptor) reactant pair a pin
    /// could take, with its label, for buttons the keyboard reaches.
    routes: Vec<(u64, u64, String)>,
    /// The user already ran a barrier with this map, or pinned all of it.
    accepted: bool,
    /// The user already ran a barrier with this map from the sheet.
    reviewed: bool,
    /// The user already ran this map with Run energy only.
    energy_accepted: bool,
    /// Older files carry map numbers of unknown origin, which pins may re-solve.
    legacy: bool,
}

struct ReviewOptions {
    /// Hydrogen pins of the last run of this reaction.
    hydrogens: Vec<HydrogenPin>,
    mode: Mode,
    explicit: bool,
    retry: Option<Retry>,
    energy_fallback: bool,
    free_energy: bool,
}

impl Dialog {
    fn heading(&self) -> &'static str {
        match self.mode {
            Mode::Energy => "Calculate reaction energy",
            Mode::TransitionState => "Which bonds change?",
        }
    }

    fn subtitle(&self) -> Option<&'static str> {
        if self
            .mapping
            .proposal()
            .is_some_and(|proposal| proposal.multiple_best)
        {
            Some("Several atom maps fit this drawing. Check the proposal, or draw the atom map.")
        } else if self.mode == Mode::Energy {
            Some("Review the atom correspondence and species charges.")
        } else {
            None
        }
    }

    /// The line under the pictures. A pending question outranks a refusal,
    /// which outranks the hint.
    fn pin_notice(&self) -> Option<Notice<'_>> {
        if let Some(numbers) = &self.pins.confirm {
            return Some(Notice::Confirm(
                RemapError::ReplaceImportedMaps(numbers.clone()).to_string(),
            ));
        }
        if let Some((_, reason)) = &self.pins.refused {
            return Some(Notice::Refused(reason));
        }
        let transfers = self
            .changes
            .as_ref()
            .is_ok_and(|changes| !changes.transfers.is_empty());
        self.pinnable().then_some(Notice::Hint(match self.pins.pick {
            Some(Pick::Atom(_)) => "Now click its partner on the other side.",
            Some(Pick::Hydrogen(_)) => "Now click the atom that gets this H.",
            None if transfers => {
                "Wrong pair? Click a reactant atom, then its product atom. Wrong H? Click its H, then where it goes."
            }
            None => "Wrong pair? Click a reactant atom, then its product atom.",
        }))
    }

    /// A barrier was asked for, but the map keeps every bond, as in an E/Z
    /// isomerization or a conformer comparison. Run gives ΔE alone until a
    /// pin sets a reaction.
    fn energy_only(&self) -> bool {
        self.mode == Mode::TransitionState
            && self.scheme.is_none()
            && !matches!(self.mapping, Mapping::Failed(_))
            && self.plan == Err(TsPlanError::NoChange)
    }

    /// A map with no bond changes needs its own energy-only run: a barrier
    /// review or a full set of pins does not choose energy alone. Energy
    /// runs accept either kind.
    fn map_accepted(&self) -> bool {
        if self.energy_only() {
            self.energy_accepted
        } else if self.mode == Mode::Energy {
            self.accepted || self.energy_accepted
        } else {
            self.accepted
        }
    }

    /// Runs only the energy batch and leaves the drawing's map alone. Like
    /// every energy run, it saves inferred reactant and product roles,
    /// because the results attach to the saved reaction.
    fn energy_alone(&self) -> bool {
        self.energy_only() || (self.mode == Mode::Energy && self.energy_accepted)
    }

    /// A 2→2 search adds the complex it starts from to the drawing.
    pub(super) fn encounter_line(&self) -> Option<&'static str> {
        (self.mode == Mode::TransitionState
            && !self.energy_only()
            && self.scheme.is_none()
            && self.plan.as_ref().is_ok_and(|plan| plan.shape == (2, 2)))
        .then_some(ENCOUNTER_LINE)
    }

    fn free_energy_line(&self) -> Option<&'static str> {
        self.free_energy.then_some(if self.scheme.is_some() {
            "Calculate the barrier free energy at 298.15 K"
        } else if self.mode == Mode::TransitionState && !self.energy_only() {
            "Report ΔG and ΔG‡ at 298.15 K"
        } else {
            "Report ΔG at 298.15 K"
        })
    }

    fn run_label(&self) -> String {
        if self.scheme.is_some() {
            return "Accept atom map".into();
        }
        if self.energy_only() {
            return "Run energy only".into();
        }
        if self.mode == Mode::Energy {
            return self.heading().into();
        }
        match &self.changes {
            Ok(changes) if !changes.action.is_empty() => format!("Run: {}", changes.action),
            _ => "Run transition-state search".into(),
        }
    }

    fn state_summary(&self) -> String {
        let mut charged = 0;
        let mut open_shell = 0;
        for input in &self.inputs {
            let Ok(charge) = input.charge.trim().replace('−', "-").parse::<i32>() else {
                return "Check species charges and unpaired electrons".into();
            };
            let Ok(unpaired) = input.unpaired.trim().parse::<u32>() else {
                return "Check species charges and unpaired electrons".into();
            };
            charged += usize::from(charge != 0);
            open_shell += usize::from(unpaired != 0);
        }
        let charge = match charged {
            0 => "All species neutral".into(),
            1 => "1 charged species".into(),
            count => format!("{count} charged species"),
        };
        let spin = match open_shell {
            0 => "no unpaired electrons".into(),
            1 => "1 species with unpaired electrons".into(),
            count => format!("{count} species with unpaired electrons"),
        };
        format!("{charge}, {spin}")
    }

    fn pictures(&self, source: &Document) -> Option<[Picture; 2]> {
        let reaction = reactions::preview(source, self.arrow).ok()?;
        let start = self
            .plan
            .as_ref()
            .ok()
            .filter(|_| self.mode == Mode::TransitionState)
            .map(|plan| plan.start);
        let changes = self.changes.as_ref().ok();
        // Each transfer's look, the pinned ones first matched to the pins.
        let mut pinned: Vec<_> = self
            .pins
            .hydrogens
            .iter()
            .filter_map(|pin| {
                Some((
                    source.atom(pin.donor)?.map_num,
                    source.atom(pin.acceptor)?.map_num,
                ))
            })
            .collect();
        let transfers: Vec<_> = changes
            .map(|changes| changes.transfers.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|&transfer| {
                let pair = (transfer.from, transfer.to);
                let tone = if let Some(index) = pinned
                    .iter()
                    .position(|&p| p == pair)
                    .filter(|_| !transfer.fixed)
                {
                    pinned.swap_remove(index);
                    HydrogenTone::Pinned
                } else if self.hydrogen_choice.is_some() && !transfer.fixed {
                    HydrogenTone::Ambiguous
                } else {
                    HydrogenTone::Automatic
                };
                (transfer, tone)
            })
            .collect();
        let dihydrogen = changes.and_then(|changes| changes.dihydrogen.as_ref());
        // Reactants stay on the left so a pin never moves under the pointer.
        Some([Side::Reactant, Side::Product].map(|side| {
            let participants = match side {
                Side::Reactant => &reaction.reactants,
                Side::Product => &reaction.products,
            };
            let atoms: Vec<_> = participants
                .iter()
                .flat_map(|participant| participant.atoms.iter().copied())
                .collect();
            Picture {
                label: match (side, start == Some(side)) {
                    (Side::Reactant, true) => "Reactants (search start)",
                    (Side::Product, true) => "Products (search start)",
                    (Side::Reactant, false) => "Reactants",
                    (Side::Product, false) => "Products",
                },
                preview: Preview::for_pins(source, &atoms),
                marks: self.changes.as_ref().map_or_else(
                    |_| Vec::new(),
                    |changes| changes.marks_for_side(source, side, &atoms),
                ),
                chips: atoms
                    .iter()
                    .filter_map(|&atom| {
                        let drawn = source.atom(atom).filter(|a| a.map_num != 0)?;
                        Some(MapChip {
                            atom,
                            number: drawn.map_num,
                            pinned: drawn.map_origin == MapOrigin::User,
                        })
                    })
                    .collect(),
                hydrogens: hydrogen_chips(source, &atoms, &transfers, dihydrogen),
            }
        }))
    }

    fn images(&self) -> Result<usize, String> {
        if self.retry.is_some() {
            return Ok(20);
        }
        self.path_points
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|points| (10..=20).contains(points))
            .ok_or_else(|| "Enter a whole number from 10 to 20 for the path points.".into())
    }

    fn refresh(&mut self, source: &Document, candidate: &Document) {
        self.plan = species::review_plan(candidate, self.arrow, &self.inputs);
        self.barrier_note = species::barrier_note(candidate, &self.inputs, &self.plan);
        // Once pinning starts, a refused plan is shown rather than switching
        // the sheet to reaction energy, so the pin can still be removed.
        let source = if self.energy_fallback
            && (self.barrier_note.is_some()
                || self
                    .plan
                    .as_ref()
                    .is_err_and(|error| *error != TsPlanError::NoChange))
            && self.pins.original.is_none()
        {
            self.mode = Mode::Energy;
            source
        } else {
            candidate
        };
        self.hydrogen_choice = None;
        if self.mode == Mode::TransitionState
            && let Ok(plan) = &mut self.plan
        {
            let dropped;
            (self.hydrogen_choice, dropped) =
                solve_hydrogens(candidate, self.arrow, plan, &mut self.pins.hydrogens);
            if let Some(problem) = dropped {
                self.pins.refused = Some((
                    Vec::new(),
                    match problem {
                        PinProblem::MapChanged => MAP_CHANGED_NOTE,
                        PinProblem::Fit(_) => PIN_UNFIT_NOTE,
                    }
                    .into(),
                ));
            }
        } else if self.mode == Mode::TransitionState
            && self.plan == Err(TsPlanError::NoChange)
            && !self.pins.hydrogens.is_empty()
        {
            // Nothing moves under the corrected map, so no H pin fits.
            self.pins.hydrogens.clear();
            self.pins.refused = Some((Vec::new(), PIN_UNFIT_NOTE.into()));
        }
        let plan = self
            .plan
            .as_ref()
            .ok()
            .filter(|plan| self.mode == Mode::TransitionState || plan.dihydrogen.is_some());
        let changes_source = if plan.is_some_and(|plan| plan.dihydrogen.is_some()) {
            candidate
        } else {
            source
        };
        self.changes = Changes::read(changes_source, self.arrow, plan);
        self.pictures = self.pictures(source);
        self.pin_labels = self.label_pins(source);
        self.routes = self.list_routes(source);
    }

    /// While an H choice waits, every pin still open: each donor with an
    /// unpinned H to each acceptor with room, in map order.
    fn list_routes(&self, doc: &Document) -> Vec<(u64, u64, String)> {
        let Some(changes) = self
            .changes
            .as_ref()
            .ok()
            .filter(|_| self.hydrogen_choice.is_some())
        else {
            return Vec::new();
        };
        let number = |id| doc.atom(id).map(|atom| atom.map_num);
        let mut open = [BTreeMap::<u32, i32>::new(), BTreeMap::new()];
        for transfer in changes.transfers.iter().filter(|t| !t.fixed) {
            *open[0].entry(transfer.from).or_default() += 1;
            *open[1].entry(transfer.to).or_default() += 1;
        }
        for pin in &self.pins.hydrogens {
            for (counts, id) in open.iter_mut().zip([pin.donor, pin.acceptor]) {
                if let Some(count) = number(id).and_then(|n| counts.get_mut(&n)) {
                    *count -= 1;
                }
            }
        }
        let [left, _] = sides(doc, self.arrow);
        let reactant = |map: u32| {
            left.iter()
                .copied()
                .find(|&id| number(id) == Some(map))
                .and_then(|id| Some((id, doc.atom(id)?)))
        };
        let [donors, acceptors] = open.map(|counts| {
            counts
                .into_iter()
                .filter(|&(_, count)| count > 0)
                .filter_map(|(map, _)| reactant(map))
                .collect::<Vec<_>>()
        });
        donors
            .iter()
            .flat_map(|&(d, donor)| {
                acceptors.iter().map(move |&(a, acceptor)| {
                    let label = format!(
                        "{}{} → {}{}",
                        donor.element, donor.map_num, acceptor.element, acceptor.map_num
                    );
                    (d, a, label)
                })
            })
            .collect()
    }

    fn label_pins(&self, doc: &Document) -> Vec<String> {
        let label = |id| {
            doc.atom(id).map_or_else(
                || "?".into(),
                |atom| format!("{}{}", atom.element, atom.map_num),
            )
        };
        self.pins
            .hydrogens
            .iter()
            .map(|pin| format!("{} → {}", label(pin.donor), label(pin.acceptor)))
            .collect()
    }

    /// Run waits on this while least motion cannot settle the hydrogens.
    fn hydrogen_note(&self) -> Option<&'static str> {
        self.hydrogen_choice.map(hydrogen_note)
    }

    fn barrier_refusal(&self) -> Option<String> {
        if !self.energy_fallback || self.mode != Mode::Energy {
            return None;
        }
        match &self.mapping {
            Mapping::Failed(error) => Some(error.clone()),
            _ => self
                .barrier_note
                .map(str::to_owned)
                .or_else(|| self.plan.as_ref().err().map(ToString::to_string)),
        }
    }

    fn can_run(&self, species: &[Species]) -> Result<(), String> {
        if matches!(self.mapping, Mapping::Finding) || self.pins.busy {
            return Err("Finding atom correspondence…".into());
        }
        if self.pins.confirm.is_some() {
            return Err("Replace the imported map or cancel the pin.".into());
        }
        if self.mode == Mode::TransitionState {
            if let Some(note) = self.barrier_note {
                return Err(note.into());
            }
            if let Mapping::Failed(error) = &self.mapping {
                return Err(error.clone());
            }
            if self.energy_only() {
                return Ok(());
            }
            let plan = self.plan.as_ref().map_err(|error| match error {
                TsPlanError::Shape { .. } => SHAPE_NOTE.into(),
                TsPlanError::NoChange => NO_CHANGE_NOTE.into(),
                _ => error.to_string(),
            })?;
            self.images()?;
            species::ts_state(species, plan.start)?;
            // Last, so a scheme step can tell this from reasons to skip it.
            if let Some(note) = self.hydrogen_note() {
                return Err(note.into());
            }
        }
        Ok(())
    }

    /// Whether "Orbitals along the path" can run with this map, or the one-line reason.
    /// Scans offer only for a single reaction, not a scheme step or an energy run.
    pub(super) fn scan_ready(&self) -> Option<Result<(), String>> {
        if self.mode != Mode::TransitionState || self.scheme.is_some() || self.retry.is_some() {
            return None;
        }
        Some((|| {
            if matches!(self.mapping, Mapping::Finding) || self.pins.busy {
                return Err("Finding atom correspondence…".into());
            }
            if self.pins.confirm.is_some() {
                return Err("Replace the imported map or cancel the pin.".into());
            }
            if let Mapping::Failed(error) = &self.mapping {
                return Err(error.clone());
            }
            let plan = self.plan.as_ref().map_err(|error| match error {
                TsPlanError::NoChange => SCAN_NO_FORMING.into(),
                TsPlanError::Unmapped { .. } | TsPlanError::UnmappedHydrogen => {
                    "Map the reaction to follow its orbitals".into()
                }
                TsPlanError::Shape { .. } => SHAPE_NOTE.into(),
                _ => error.to_string(),
            })?;
            // The engine's refusals, checked before the click.
            if plan.shape.0 != 2 {
                return Err("Orbitals along the path needs two reactants for now".into());
            }
            if plan.shape.1 != 1 {
                return Err("Orbitals along the path needs one product molecule".into());
            }
            let forming = if plan.start == Side::Product {
                &plan.break_
            } else {
                &plan.form
            };
            if forming.is_empty() {
                return Err(SCAN_NO_FORMING.into());
            }
            if species::validate(&self.inputs)?
                .iter()
                .any(|s| s.multiplicity != 1)
            {
                return Err("Orbitals along the path needs closed-shell molecules".into());
            }
            Ok(())
        })())
    }

    fn validate(&self) -> Result<Vec<Species>, String> {
        let species = species::validate(&self.inputs)?;
        self.can_run(&species)?;
        Ok(species)
    }

    fn needs_review(&self) -> bool {
        if self.endpoint_warning {
            return true;
        }
        if self.energy_fallback && self.mode == Mode::Energy {
            return self.validate().is_err();
        }
        let unsure = match &self.mapping {
            Mapping::Drawing => false,
            Mapping::Proposed(proposal) => {
                !proposal.complete
                    || proposal.multiple_best
                    || proposal.unmatched_reactants != 0
                    || proposal.unmatched_products != 0
            }
            Mapping::Finding | Mapping::Failed(_) => true,
        };
        let dihydrogen = self
            .plan
            .as_ref()
            .is_ok_and(|plan| plan.dihydrogen.is_some());
        let hydrogens = (self.mode != Mode::Energy || !dihydrogen)
            && !self
                .changes
                .as_ref()
                .is_ok_and(|changes| !changes.moves_hydrogen);
        // A wrong automatic map is caught before its first run; a map run
        // from this sheet before reruns without it.
        let first_run = self.mode == Mode::TransitionState && self.scheme.is_none();
        self.explicit
            || self.unmapped_isotope_hydrogen
            || matches!(self.mapping, Mapping::Finding | Mapping::Failed(_))
            || (!self.map_accepted() && (first_run || unsure || hydrogens))
            || self.validate().is_err()
    }

    /// The step as the mapper sees it: inferred roles, and clicked-off user
    /// pins demoted so the re-solve may move them.
    fn detached<'a>(&'a self, doc: &'a Document) -> Result<Cow<'a, Document>, String> {
        let doc = self.scheme.as_ref().map_or(doc, |(_, doc)| doc.as_ref());
        let mut source = with_roles(doc, self.arrow)?;
        if !self.pins.released.is_empty() {
            let [left, right] = sides(&source, self.arrow);
            let edited = source.to_mut();
            for id in left.iter().chain(&right) {
                if let Some(atom) = edited.atom_mut(*id)
                    && atom.map_origin == MapOrigin::User
                    && self.pins.released.contains(&atom.map_num)
                {
                    atom.map_origin = MapOrigin::Automatic;
                }
            }
        }
        Ok(source)
    }

    /// One pin edit at a time: clicks wait for the pending re-solve, which
    /// takes milliseconds, so a reply never meets a newer edit.
    fn pinnable(&self) -> bool {
        self.mode == Mode::TransitionState
            && !matches!(self.mapping, Mapping::Finding)
            && self.pins.confirm.is_none()
            && !self.pins.busy
    }

    fn sync_rings(&mut self) {
        let pins = &mut self.pins;
        pins.rings = pins
            .pick
            .map(|(Pick::Atom(atom) | Pick::Hydrogen(atom))| (atom, false))
            .into_iter()
            .chain(
                pins.refused
                    .iter()
                    .flat_map(|(atoms, _)| atoms.iter().map(|&a| (a, true))),
            )
            .collect();
    }

    fn pin(&mut self, atom: u64, doc: &Document) -> Task<Message> {
        if !self.pinnable() {
            return Task::none();
        }
        let Ok(source) = self.detached(doc).map(Cow::into_owned) else {
            return Task::none();
        };
        let [left, right] = sides(&source, self.arrow);
        // An H goes to an atom on the other side; a click on the same side
        // is an ordinary atom click.
        if let Some(Pick::Hydrogen(donor)) = self.pins.pick {
            if left.contains(&donor) != left.contains(&atom) {
                self.pin_transfer(donor, atom, doc);
                return Task::none();
            }
            self.pins.pick = None;
        }
        let reactant = left.contains(&atom);
        if !reactant && !right.contains(&atom) {
            return Task::none();
        }
        let user_number = |id| {
            source
                .atom(id)
                .filter(|a| a.map_num != 0 && a.map_origin == MapOrigin::User)
                .map(|a| a.map_num)
        };
        let pair_of = |pins: &Pins, id| {
            pins.pairs
                .iter()
                .find(|&&(a, b)| a == id || b == id)
                .copied()
        };
        self.pins.refused = None;
        let pick = match self.pins.pick.take() {
            Some(Pick::Atom(first)) => Some(first),
            _ => None,
        };
        let task = match pick {
            None => {
                if let Some(pair) = pair_of(&self.pins, atom) {
                    self.pins.pairs.retain(|p| *p != pair);
                } else if let Some(number) = user_number(atom) {
                    self.pins.released.push(number);
                } else {
                    self.pins.pick = Some(Pick::Atom(atom));
                    self.sync_rings();
                    return Task::none();
                }
                self.pins.added = None;
                self.remap(doc)
            }
            Some(first) if first == atom => Task::none(),
            Some(first) if left.contains(&first) == reactant => {
                self.pins.pick = Some(Pick::Atom(atom));
                Task::none()
            }
            Some(first) => {
                let (a, b) = if reactant {
                    (atom, first)
                } else {
                    (first, atom)
                };
                let taken = [a, b]
                    .iter()
                    .any(|&id| pair_of(&self.pins, id).is_some() || user_number(id).is_some());
                if let Some(reason) = refusal(&source, a, b, taken) {
                    self.pins.refused = Some((vec![a, b], reason));
                    Task::none()
                } else {
                    self.pins.pairs.push((a, b));
                    self.pins.added = Some((a, b));
                    self.remap(doc)
                }
            }
        };
        self.sync_rings();
        task
    }

    /// The step as the mapper sees it, and with the current map applied.
    fn documents(&self, doc: &Document) -> Option<(Document, Document)> {
        let source = self.detached(doc).ok()?.into_owned();
        let candidate = match self.mapping.proposal() {
            Some(proposal) => proposal.apply(&source, true).ok()?,
            None => source.clone(),
        };
        Some((source, candidate))
    }

    /// A hydrogen chip clicked: start a pin from its donor while it still
    /// gives unpinned H, otherwise remove the donor's pins.
    fn pick_hydrogen(&mut self, donor: Option<u64>, doc: &Document) -> Task<Message> {
        if !self.pinnable() {
            return Task::none();
        }
        self.pins.refused = None;
        let Some(donor) = donor else {
            self.pins.pick = None;
            self.pins.refused = Some((Vec::new(), "Nothing to choose for this H.".into()));
            self.sync_rings();
            return Task::none();
        };
        let Some((source, candidate)) = self.documents(doc) else {
            return Task::none();
        };
        let number = candidate
            .atom(donor)
            .map(|atom| atom.map_num)
            .filter(|&n| n != 0);
        let gives = self.changes.as_ref().map_or(0, |changes| {
            changes
                .transfers
                .iter()
                .filter(|transfer| !transfer.fixed && Some(transfer.from) == number)
                .count()
        });
        let donor_number = |pin: &HydrogenPin| candidate.atom(pin.donor).map(|atom| atom.map_num);
        let pinned = self
            .pins
            .hydrogens
            .iter()
            .filter(|pin| donor_number(pin) == number)
            .count();
        if self.pins.pick == Some(Pick::Hydrogen(donor)) {
            self.pins.pick = None;
        } else if pinned > 0 && pinned >= gives {
            self.pins.pick = None;
            self.pins
                .hydrogens
                .retain(|pin| donor_number(pin) != number);
            self.refresh(&source, &candidate);
        } else {
            self.pins.pick = Some(Pick::Hydrogen(donor));
        }
        self.sync_rings();
        Task::none()
    }

    /// Pin one hydrogen from `donor` to `acceptor`, clicked on opposite
    /// sides, and re-solve the other transfers. Nothing needs the mapper.
    fn pin_transfer(&mut self, donor: u64, acceptor: u64, doc: &Document) {
        self.pins.pick = None;
        self.pins.refused = None;
        if let Some((source, candidate)) = self.documents(doc)
            && let Ok(plan) = &self.plan
        {
            let mut pins = self.pins.hydrogens.clone();
            let refusal = match HydrogenPin::new(&candidate, self.arrow, donor, acceptor) {
                Some(pin) => {
                    pins.push(pin);
                    pin_hydrogens(&candidate, self.arrow, &mut plan.clone(), &pins).err()
                }
                None => Some((
                    0,
                    PinProblem::Fit(PinRefusal {
                        donor: true,
                        pinned: false,
                    }),
                )),
            };
            match refusal {
                None => {
                    self.pins.hydrogens = pins;
                    self.refresh(&source, &candidate);
                }
                Some((_, problem)) => {
                    let reason = match problem {
                        PinProblem::Fit(refusal) => {
                            transfer_refusal(&candidate, donor, acceptor, refusal)
                        }
                        PinProblem::MapChanged => MAP_CHANGED_NOTE.into(),
                    };
                    self.pins.refused = Some((vec![donor, acceptor], reason));
                }
            }
        }
        self.sync_rings();
    }

    /// Remove one H pin, from its button under the pictures.
    fn unpin_hydrogen(&mut self, index: usize, doc: &Document) -> Task<Message> {
        if !self.pinnable() || index >= self.pins.hydrogens.len() {
            return Task::none();
        }
        self.pins.refused = None;
        if let Some((source, candidate)) = self.documents(doc) {
            self.pins.hydrogens.remove(index);
            self.refresh(&source, &candidate);
        }
        self.sync_rings();
        Task::none()
    }

    /// Re-solve the step around the pins off the UI thread. A newer request
    /// supersedes older replies; with no pins left, the opening map returns.
    fn remap(&mut self, doc: &Document) -> Task<Message> {
        self.pins.seq += 1;
        self.pins.confirm = None;
        if self.pins.pairs.is_empty() && self.pins.released.is_empty() {
            self.pins.busy = false;
            self.pins.confirmed.clear();
            if let Some(mapping) = self.pins.original.take()
                && let Ok(source) = self.detached(doc).map(Cow::into_owned)
            {
                let candidate = mapping
                    .proposal()
                    .and_then(|proposal| proposal.apply(&source, true).ok())
                    .unwrap_or_else(|| source.clone());
                self.mapping = mapping;
                self.refresh(&source, &candidate);
            }
            return Task::none();
        }
        let source = match self.detached(doc) {
            Ok(source) => source.into_owned(),
            Err(reason) => {
                self.pins.refused = Some((Vec::new(), reason));
                return Task::none();
            }
        };
        if self.pins.original.is_none() {
            self.pins.original = Some(self.mapping.clone());
        }
        self.pins.busy = true;
        let (id, seq, arrow) = (self.id, self.pins.seq, self.arrow);
        let pairs = self.pins.pairs.clone();
        let confirmed = self.pins.confirmed.clone();
        Task::perform(
            async move {
                reshiki::task::spawn_blocking(move || {
                    remap_replacing_imported(&source, arrow, &pairs, &confirmed, Budget::default())
                })
                .await
                .map_err(|e| RemapError::Invalid(format!("Atom mapping failed: {e}")))?
                .map(Arc::new)
            },
            move |result| send(Action::Remapped(id, seq, result)),
        )
    }

    fn remapped(
        &mut self,
        seq: u64,
        result: Result<Arc<Proposal>, RemapError>,
        doc: &Document,
    ) -> Task<Message> {
        if seq != self.pins.seq {
            return Task::none();
        }
        self.pins.busy = false;
        let result = result.and_then(|proposal| {
            let source = self.detached(doc)?.into_owned();
            let candidate = proposal.apply(&source, true)?;
            Ok((source, candidate, proposal))
        });
        let task = match result {
            Ok((source, candidate, proposal)) => {
                self.pins.added = None;
                self.mapping = Mapping::Proposed(proposal);
                self.refresh(&source, &candidate);
                Task::none()
            }
            Err(RemapError::ReplaceImportedMaps(numbers)) => {
                self.pins.confirm = Some(numbers);
                Task::none()
            }
            Err(RemapError::Invalid(reason)) => match self.pins.added.take() {
                Some(pair) => {
                    self.pins.pairs.retain(|p| *p != pair);
                    self.pins.refused = Some((vec![pair.0, pair.1], reason));
                    self.remap(doc)
                }
                None => {
                    self.mapping = Mapping::Failed(reason);
                    Task::none()
                }
            },
        };
        self.sync_rings();
        task
    }

    fn imported(&mut self, replace: bool, doc: &Document) -> Task<Message> {
        let Some(numbers) = self.pins.confirm.take() else {
            return Task::none();
        };
        if replace {
            self.pins.confirmed.extend(numbers);
        } else if let Some(pair) = self.pins.added.take() {
            self.pins.pairs.retain(|p| *p != pair);
        }
        let task = self.remap(doc);
        self.sync_rings();
        task
    }

    /// Whether the line under the actions shows why Run waits. While an H
    /// is picked, the hint already asks for the next click, so the line
    /// does not repeat the first one.
    fn shows_run_error(&self, error: &str) -> bool {
        self.pins.confirm.is_none()
            && !(matches!(self.pins.pick, Some(Pick::Hydrogen(_)))
                && self.hydrogen_note() == Some(error))
    }

    /// The sheet asks for an isotope map only while the map lacks one;
    /// once a proposal maps the isotope, its move shows like any other.
    fn isotope_note(&self) -> bool {
        self.unmapped_isotope_hydrogen
            && matches!(self.changes, Err(TsPlanError::UnmappedIsotopeHydrogen))
    }

    fn visible(&self) -> bool {
        self.explicit
            || self.endpoint_warning
            || self.unmapped_isotope_hydrogen
            || !matches!(self.mapping, Mapping::Finding)
            || species::validate(&self.inputs).is_err()
    }
}

/// One chip per donor and kind of hydrogen, and one for H₂, placed on
/// this side's `atoms`. Mapped hydrogens follow their map: nothing to pick.
fn hydrogen_chips(
    doc: &Document,
    atoms: &[u64],
    transfers: &[(Transfer, HydrogenTone)],
    dihydrogen: Option<&(Vec<u64>, Vec<u32>)>,
) -> Vec<HydrogenChip> {
    let by_map: BTreeMap<u32, u64> = atoms
        .iter()
        .filter_map(|&id| Some((doc.atom(id).filter(|a| a.map_num != 0)?.map_num, id)))
        .collect();
    let mut groups: Vec<((u64, &str, bool), HydrogenChip)> = Vec::new();
    for &(transfer, tone) in transfers {
        let (Some(&from), Some(&to)) = (by_map.get(&transfer.from), by_map.get(&transfer.to))
        else {
            continue;
        };
        let key = (from, transfer.label, transfer.fixed);
        match groups.iter_mut().find(|(seen, _)| *seen == key) {
            Some((_, chip)) => chip.to.push((to, tone)),
            None => groups.push((
                key,
                HydrogenChip {
                    from: vec![from],
                    to: vec![(to, tone)],
                    label: String::new(),
                    tone,
                    pick: (!transfer.fixed).then_some(from),
                },
            )),
        }
    }
    let mut chips = Vec::with_capacity(groups.len() + 1);
    for ((_, label, _), mut chip) in groups {
        let count = chip.to.len();
        chip.label = if count > 1 {
            format!("{count}{label}")
        } else {
            label.into()
        };
        let tones = || chip.to.iter().map(|&(_, tone)| tone);
        chip.tone = if tones().any(|tone| tone == HydrogenTone::Ambiguous) {
            HydrogenTone::Ambiguous
        } else if tones().all(|tone| tone == HydrogenTone::Pinned) {
            HydrogenTone::Pinned
        } else {
            HydrogenTone::Automatic
        };
        chips.push(chip);
    }
    if let Some((hydrogens, sites)) = dihydrogen {
        let to: Vec<_> = sites
            .iter()
            .filter_map(|site| Some((*by_map.get(site)?, HydrogenTone::Automatic)))
            .collect();
        let molecules = hydrogens.len() / 2;
        if !to.is_empty() {
            chips.push(HydrogenChip {
                from: hydrogens
                    .iter()
                    .copied()
                    .filter(|id| atoms.contains(id))
                    .collect(),
                to,
                label: if molecules > 1 {
                    format!("{molecules}H₂")
                } else {
                    "H₂".into()
                },
                tone: HydrogenTone::Automatic,
                pick: None,
            });
        }
    }
    chips
}

pub(in crate::app) fn reaction_arrow(doc: &Document, id: u64) -> bool {
    doc.arrows.iter().any(|arrow| {
        arrow.id == id
            && arrow.purpose.is_chemistry()
            && reshiki::arrows::Preset::from_kind(&arrow.kind)
                .reaction_role_refusal()
                .is_none()
    })
}

fn send(action: Action) -> Message {
    Message::Xtb(XtbAction::Ts(TsAction::ReviewSheet(action)))
}

pub(super) fn scheme_plan(doc: &Document, arrow: u64) -> Result<TsPlan, TsPlanError> {
    let source = with_roles(doc, arrow).map_err(|_| TsPlanError::NotReaction)?;
    ts_plan::plan(&source, arrow)
}

/// Each reviewed species' atoms and net charge, as the scan's endpoints use them.
pub(super) fn scan_charges(dialog: &Dialog) -> Vec<(Vec<u64>, i32)> {
    species::validate(&dialog.inputs)
        .unwrap_or_default()
        .into_iter()
        .filter(|s| !s.atoms.is_empty())
        .map(|s| (s.atoms, s.charge))
        .collect()
}

/// Whether `arrow` is a 2→2 reaction, whatever charges its species are
/// drawn with: the review sheet sets those.
pub(super) fn two_to_two(doc: &Document, arrow: u64) -> bool {
    current_plan(doc, arrow).is_ok_and(|plan| plan.shape == (2, 2))
}

pub(super) fn current_plan(doc: &Document, arrow: u64) -> Result<TsPlan, TsPlanError> {
    let drawn = ts_plan::plan_for_review(doc, arrow);
    if drawn.is_ok() {
        return drawn;
    }
    let Ok(reaction) = reactions::preview(doc, arrow) else {
        return drawn;
    };
    if species::hydrogen_conditions(doc, &reaction)
        .next()
        .is_none()
    {
        return drawn;
    }
    let (inputs, _) = species::inputs(doc, &reaction).map_err(TsPlanError::Unsupported)?;
    species::review_plan(doc, arrow, &inputs)
}

pub(super) fn barrier_refusal(plan: &Result<TsPlan, TsPlanError>) -> Option<String> {
    let error = plan.as_ref().err()?;
    match error {
        TsPlanError::NotReaction
        | TsPlanError::Unmapped { .. }
        | TsPlanError::UnmappedHydrogen
        | TsPlanError::UnmappedIsotopeHydrogen => None,
        _ => Some(error.to_string()),
    }
}

pub(super) fn species_formula(doc: &Document, atoms: &[u64]) -> Option<String> {
    species::species_formula(doc, atoms)
}

pub(super) fn balanced_hydrogen(doc: &Document, reaction: &reactions::Reaction) -> Option<u32> {
    species::hydrogen_conditions(doc, reaction).next()?;
    let (inputs, _) = species::inputs(doc, reaction).ok()?;
    species::added_hydrogen(&inputs)
}

pub(in crate::app) fn modal_key(key: &Key, modifiers: Modifiers) -> Option<Message> {
    match key {
        Key::Named(Named::Escape) if modifiers.is_empty() => Some(send(Action::Cancel)),
        Key::Named(Named::Enter) if modifiers.command() => Some(send(Action::Accept)),
        _ => None,
    }
}

impl App {
    pub(in crate::app) fn xtb_reaction_supports_barrier(&self, arrow: u64) -> bool {
        if !reaction_arrow(&self.tab.doc, arrow) {
            return false;
        }
        let Ok(source) = with_roles(&self.tab.doc, arrow) else {
            return false;
        };
        let Ok(reaction) = reshiki::reaction_mapping::reaction(&source, arrow) else {
            return false;
        };
        reaction.ready()
            && reaction
                .reactants
                .iter()
                .chain(&reaction.products)
                .all(|participant| participant.coefficient == 1)
            && species::shape(&source, reaction).is_ok_and(|shape| matches!(shape, (1 | 2, 1 | 2)))
    }

    pub(in crate::app) fn xtb_can_calculate_reaction(&self, arrow: u64) -> bool {
        let choices = &self.tab.xtb.ts_card;
        available()
            && reaction_arrow(&self.tab.doc, arrow)
            && !self.tab.busy
            && !self.xtb_running()
            && !self.tab.xtb.energy_state.in_progress()
            && !self.ts_review_open()
            && self.tab.optimization.is_none()
            && self.tab.model_job.is_none()
            && !self.tab.drawing_edit_active()
            && (choices.reaction_energy
                || choices.free_energy
                || (choices.barrier && self.xtb_reaction_supports_barrier(arrow)))
    }

    pub(super) fn xtb_calculate_reaction(&mut self, arrow: u64) -> Task<Message> {
        if !self.xtb_can_calculate_reaction(arrow) {
            return Task::none();
        }
        let choices = &self.tab.xtb.ts_card;
        let mode = if choices.barrier {
            Mode::TransitionState
        } else {
            Mode::Energy
        };
        let energy_fallback = choices.barrier && (choices.reaction_energy || choices.free_energy);
        self.xtb_review_open_inner(mode, Some(arrow), false, None, energy_fallback)
    }

    pub(in crate::app) fn xtb_review_target(&self) -> Option<u64> {
        let doc = &self.tab.doc;
        if let Some(arrow) = self.selected_reaction_arrow() {
            return reaction_arrow(doc, arrow.id).then_some(arrow.id);
        }
        let mut candidates = doc
            .arrows
            .iter()
            .filter(|arrow| reactions::preview(doc, arrow.id).is_ok());
        let first = candidates.next()?;
        candidates.next().is_none().then_some(first.id)
    }

    pub(in crate::app) fn ts_review_open(&self) -> bool {
        self.tab.xtb.ts_endpoint_warning.is_some()
            || self
                .tab
                .xtb
                .ts_review
                .as_ref()
                .is_some_and(|dialog| dialog.visible() || dialog.at == self.review_stamp())
    }

    pub(in crate::app) fn ts_review_visible(&self) -> bool {
        self.tab.xtb.ts_endpoint_warning.is_some()
            || self.tab.xtb.ts_review.as_ref().is_some_and(Dialog::visible)
    }

    pub(in crate::app) fn xtb_automatic_mapping_pending(&self, arrow: u64) -> bool {
        self.tab.xtb.ts_review.as_ref().is_some_and(|dialog| {
            dialog.arrow == arrow
                && dialog.at == self.review_stamp()
                && matches!(dialog.mapping, Mapping::Finding)
                && !dialog.visible()
        })
    }

    pub(in crate::app) fn xtb_scheme_ignored(&self, arrow: u64) -> Option<Element<'_, Message>> {
        if !available() {
            return None;
        }
        let reaction = reactions::preview(&self.tab.doc, arrow).ok()?;
        let added = balanced_hydrogen(&self.tab.doc, &reaction);
        species::ignored(&self.tab.doc, &reaction, added).map(|text| line(text, Tone::Muted))
    }

    fn xtb_map_reviewed(
        &self,
        doc: &Document,
        arrow: u64,
        energy_only: bool,
        hydrogens: &[HydrogenPin],
    ) -> bool {
        map_key(doc, arrow, hydrogens).is_some_and(|key| {
            self.tab
                .xtb
                .ts_card
                .reviewed_map((self.tab.file_epoch, arrow), &key, energy_only)
        })
    }

    fn review_stamp(&self) -> (u64, u64) {
        (self.tab.file_epoch, self.tab.revision)
    }

    fn review_error(&mut self, error: String) -> Task<Message> {
        self.status = error;
        self.error = true;
        Task::none()
    }

    /// A preparation error would prevent the ordinary review sheet from opening.
    /// Let the warning be acknowledged before reporting that error.
    pub(super) fn xtb_warn_before_endpoint_error(
        &mut self,
        title: &'static str,
        reason: String,
        cycle: Option<u64>,
    ) -> Task<Message> {
        self.tab.xtb.ts_endpoint_warning = Some(EndpointWarning {
            at: self.review_stamp(),
            title,
            reason,
            cycle,
        });
        self.error = false;
        Task::none()
    }

    pub(super) fn xtb_review_open(&mut self, mode: Mode, arrow: Option<u64>) -> Task<Message> {
        self.xtb_review_open_inner(mode, arrow, false, None, false)
    }

    /// The review of a mapped reaction, shown even when its map needs no review,
    /// so Orbitals along the path is one click away.
    pub(in crate::app) fn xtb_open_scan_review(&mut self, arrow: u64) -> Task<Message> {
        self.xtb_review_show(Mode::TransitionState, Some(arrow))
    }

    pub(super) fn xtb_review_show(&mut self, mode: Mode, arrow: Option<u64>) -> Task<Message> {
        self.xtb_review_open_inner(mode, arrow, true, None, false)
    }

    pub(super) fn xtb_review_retry(&mut self, arrow: u64, retry: Retry) -> Task<Message> {
        self.xtb_review_open_inner(Mode::TransitionState, Some(arrow), true, Some(retry), false)
    }

    fn xtb_review_open_inner(
        &mut self,
        mode: Mode,
        arrow: Option<u64>,
        explicit: bool,
        retry: Option<Retry>,
        energy_fallback: bool,
    ) -> Task<Message> {
        if self
            .tab
            .xtb
            .ts_review
            .as_ref()
            .is_some_and(|dialog| dialog.at != self.review_stamp() && !dialog.visible())
        {
            self.tab.xtb.ts_review = None;
        }
        if !available() || !self.xtb_can_start() || self.ts_review_open() {
            return Task::none();
        }
        let Some(arrow) = arrow.or_else(|| self.xtb_review_target()) else {
            return self.review_error("Select a reaction arrow first".into());
        };
        self.xtb.page = Page::Xtb;
        let _ = self.show_inspector_tab(InspectorTab::Predict);
        let options = ReviewOptions {
            hydrogens: self
                .tab
                .xtb
                .ts_card
                .hydrogen_pins((self.tab.file_epoch, arrow)),
            mode,
            explicit,
            retry,
            energy_fallback,
            free_energy: self.tab.xtb.ts_card.free_energy,
        };
        let doc = &self.tab.doc;
        let endpoint_warning = reactions::preview(doc, arrow)
            .is_ok_and(|reaction| species::has_drawn_transition_state(doc, &reaction));
        match self.prepare_review(doc, arrow, options, endpoint_warning) {
            // A review leaves the selection, and so the results dock, alone
            // until Run selects the reaction.
            Ok((dialog, task)) => self.show_prepared_review(dialog, task),
            Err(reason) if endpoint_warning => {
                self.xtb_warn_before_endpoint_error("Review reaction", reason, None)
            }
            Err(reason) => self.review_error(reason),
        }
    }

    pub(super) fn xtb_review_scheme_step(
        &mut self,
        index: usize,
        document: Document,
        arrow: u64,
        free_energy: bool,
        detached_map: bool,
    ) -> Task<Message> {
        let options = ReviewOptions {
            hydrogens: Vec::new(),
            mode: Mode::TransitionState,
            explicit: false,
            retry: None,
            energy_fallback: false,
            free_energy,
        };
        match self.prepare_review(&document, arrow, options, false) {
            Ok((mut dialog, task)) => {
                dialog.scheme = Some((index, Arc::new(document)));
                dialog.detached_map = detached_map;
                self.show_prepared_review(dialog, task)
            }
            Err(reason) => self.xtb_scheme_reviewed(index, Err(reason)),
        }
    }

    fn prepare_review(
        &self,
        doc: &Document,
        arrow: u64,
        options: ReviewOptions,
        endpoint_warning: bool,
    ) -> Result<(Dialog, Task<Message>), String> {
        let ReviewOptions {
            mut hydrogens,
            mut mode,
            explicit,
            retry,
            energy_fallback,
            free_energy,
        } = options;
        let reaction = reactions::preview(doc, arrow)?;
        if !reaction.ready() {
            return Err("Assign reactants and products first".into());
        }
        let source = with_roles(doc, arrow)?;
        let (inputs, shape) = species::inputs(&source, &reaction)?;
        let added_hydrogen = species::added_hydrogen(&inputs);
        let mut plan = species::review_plan(&source, arrow, &inputs);
        let barrier_note = species::barrier_note(&source, &inputs, &plan);
        // A map with no bond changes keeps the barrier sheet, where a pin can set the reaction.
        if energy_fallback
            && plan != Err(TsPlanError::NoChange)
            && (barrier_note.is_some() || barrier_refusal(&plan).is_some())
        {
            mode = Mode::Energy;
        }
        if !explicit
            && mode == Mode::TransitionState
            && let Some(note) = barrier_note
            && species::validate(&inputs).is_ok()
        {
            return Err(note.into());
        }
        if !explicit
            && mode == Mode::TransitionState
            && let Err(
                error @ (TsPlanError::Shape { .. }
                | TsPlanError::TooLarge { .. }
                | TsPlanError::TooManyHydrogens { .. }
                | TsPlanError::Unsupported(_)),
            ) = &plan
            && species::validate(&inputs).is_ok()
        {
            return Err(match error {
                TsPlanError::Shape { .. } => SHAPE_NOTE.into(),
                _ => error.to_string(),
            });
        }
        let hydrogen_choice = match &mut plan {
            Ok(plan) if mode == Mode::TransitionState => {
                solve_hydrogens(&source, arrow, plan, &mut hydrogens).0
            }
            _ => None,
        };
        let changes = Changes::read(
            &source,
            arrow,
            plan.as_ref()
                .ok()
                .filter(|plan| mode == Mode::TransitionState || plan.dihydrogen.is_some()),
        );
        let fallback = energy_fallback && mode == Mode::Energy;
        let unmapped_isotope_hydrogen =
            !fallback && matches!(changes, Err(TsPlanError::UnmappedIsotopeHydrogen));
        let mapping = if fallback {
            Mapping::Drawing
        } else if mode == Mode::TransitionState && !matches!(shape, (1 | 2, 1 | 2)) {
            Mapping::Failed(SHAPE_NOTE.into())
        } else if reaction
            .reactants
            .iter()
            .chain(&reaction.products)
            .any(|p| p.coefficient != 1)
        {
            Mapping::Failed("Expand coefficients to review a one-to-one atom map".into())
        } else if matches!(
            changes,
            Err(TsPlanError::Unmapped { .. }
                | TsPlanError::UnmappedHydrogen
                | TsPlanError::UnmappedIsotopeHydrogen)
        ) {
            Mapping::Finding
        } else {
            Mapping::Drawing
        };
        let id = NEXT_SHEET.fetch_add(1, Ordering::Relaxed);
        let task = if free_energy {
            CalcTask::OptFreq
        } else {
            CalcTask::Optimize
        };
        let edit_species = species::validate(&inputs).is_err();
        let [left, right] = sides(&source, arrow);
        // A map the user pinned in full needs no review.
        let energy_accepted = self.xtb_map_reviewed(&source, arrow, true, &[]);
        let reviewed = self.xtb_map_reviewed(&source, arrow, false, &hydrogens);
        let accepted = reviewed
            || left.iter().chain(&right).all(|id| {
                source
                    .atom(*id)
                    .is_some_and(|a| a.map_num != 0 && a.map_origin == MapOrigin::User)
            });
        let mut dialog = Dialog {
            id,
            scheme: None,
            detached_map: false,
            at: self.review_stamp(),
            arrow,
            mode,
            retry,
            explicit,
            endpoint_warning,
            energy_fallback,
            barrier_note,
            task,
            free_energy,
            inputs,
            path_points: "15".into(),
            edit_species,
            advanced: false,
            mapping,
            plan,
            changes,
            inferred: matches!(source, Cow::Owned(_)),
            unmapped_isotope_hydrogen,
            ignored: species::ignored(&source, &reaction, added_hydrogen),
            target_stereo_note: (mode == Mode::TransitionState)
                .then(|| self.xtb_target_stereo_note(&reaction, shape))
                .flatten(),
            pictures: None,
            pins: Pins {
                hydrogens,
                ..Pins::default()
            },
            hydrogen_choice,
            pin_labels: Vec::new(),
            routes: Vec::new(),
            accepted,
            reviewed,
            energy_accepted,
            legacy: left.iter().chain(&right).any(|id| {
                source
                    .atom(*id)
                    .is_some_and(|a| a.map_num != 0 && a.map_origin == MapOrigin::Unspecified)
            }),
        };
        let finding = matches!(dialog.mapping, Mapping::Finding);
        if dialog.needs_review() {
            dialog.pictures = dialog.pictures(&source);
            dialog.pin_labels = dialog.label_pins(&source);
            dialog.routes = dialog.list_routes(&source);
        }
        let map_task = finding.then(|| {
            Task::perform(calculate(source.into_owned(), arrow), move |result| {
                send(Action::Ready(id, result))
            })
        });
        Ok((dialog, map_task.unwrap_or_else(Task::none)))
    }

    fn show_prepared_review(&mut self, dialog: Dialog, task: Task<Message>) -> Task<Message> {
        let finding = matches!(dialog.mapping, Mapping::Finding);
        if let Some((index, _)) = dialog.scheme
            && !finding
            && let Err(reason) = dialog.validate()
            && dialog.hydrogen_note() != Some(reason.as_str())
        {
            return self.xtb_scheme_reviewed(index, Err(reason));
        }
        if !dialog.needs_review() {
            return self.xtb_review_run(dialog, false);
        }
        if finding && !dialog.visible() {
            self.status = "Matching reaction atoms…".into();
            self.error = false;
        }
        self.tab.xtb.ts_review = Some(dialog);
        task
    }

    pub(super) fn xtb_review_action(&mut self, action: Action) -> Task<Message> {
        let at = self.review_stamp();
        if self.tab.xtb.ts_endpoint_warning.is_some() {
            return match action {
                Action::Cancel => {
                    self.tab.xtb.ts_endpoint_warning = None;
                    crate::app::focus_drawing()
                }
                Action::Accept => {
                    let Some(warning) = self.tab.xtb.ts_endpoint_warning.take() else {
                        return Task::none();
                    };
                    let error = if warning.at != at {
                        self.review_error(
                            "The drawing changed. Open the reaction review again.".into(),
                        )
                    } else if warning.cycle.is_some() {
                        self.xtb_scheme_setup_failed(warning.cycle, warning.reason)
                    } else {
                        self.review_error(warning.reason)
                    };
                    crate::app::focus_drawing().chain(error)
                }
                _ => Task::none(),
            };
        }
        let method = self.xtb_level().method;
        let Some(dialog) = self.tab.xtb.ts_review.as_mut() else {
            return Task::none();
        };
        match action {
            Action::Cancel => {
                if dialog.scheme.is_some() {
                    return self.xtb_scheme_action(scheme::Action::Cancel);
                }
                if !dialog.visible() {
                    self.status = "Atom matching canceled".into();
                    self.error = false;
                }
                self.tab.xtb.ts_review = None;
                return crate::app::focus_drawing();
            }
            _ if dialog.at != at => {
                if dialog.scheme.is_some() {
                    return self.xtb_scheme_action(scheme::Action::Cancel);
                }
                if !dialog.visible() {
                    self.tab.xtb.ts_review = None;
                    self.status = "Reaction changed; atom matching canceled".into();
                    self.error = false;
                }
                return Task::none();
            }
            Action::Ready(id, result)
                if id == dialog.id && matches!(dialog.mapping, Mapping::Finding) =>
            {
                let scheme_doc = dialog.scheme.as_ref().map(|(_, doc)| Arc::clone(doc));
                let result = result.and_then(|proposal| {
                    let source =
                        with_roles(scheme_doc.as_deref().unwrap_or(&self.tab.doc), dialog.arrow)?;
                    let candidate = proposal.apply(&source, true)?;
                    Ok((source, candidate, proposal))
                });
                dialog.mapping = match result {
                    Ok((source, candidate, proposal)) => {
                        dialog.refresh(&source, &candidate);
                        let scope = (self.tab.file_epoch, dialog.arrow);
                        let card = &self.tab.xtb.ts_card;
                        [dialog.accepted, dialog.energy_accepted] = [false, true].map(|energy| {
                            let pins: &[_] = if energy { &[] } else { &dialog.pins.hydrogens };
                            map_key(&candidate, dialog.arrow, pins)
                                .is_some_and(|key| card.reviewed_map(scope, &key, energy))
                        });
                        // A remembered automatic map counts as reviewed, so its
                        // silent rerun refreshes its place among the recent.
                        dialog.reviewed = dialog.accepted;
                        if dialog.energy_fallback && dialog.mode == Mode::Energy {
                            Mapping::Drawing
                        } else {
                            Mapping::Proposed(proposal)
                        }
                    }
                    Err(error) => {
                        if dialog.energy_fallback {
                            dialog.mode = Mode::Energy;
                        }
                        Mapping::Failed(error)
                    }
                };
                if let Some((index, _)) = dialog.scheme
                    && let Err(reason) = dialog.validate()
                    && dialog.hydrogen_note() != Some(reason.as_str())
                {
                    self.tab.xtb.ts_review = None;
                    return self.xtb_scheme_reviewed(index, Err(reason));
                }
                if !dialog.needs_review()
                    && let Some(dialog) = self.tab.xtb.ts_review.take()
                {
                    return if dialog.scheme.is_some() || self.xtb_can_start() {
                        self.xtb_review_run(dialog, false)
                    } else {
                        Task::none()
                    };
                }
            }
            Action::Ready(..) => {}
            Action::Pin(atom) => return dialog.pin(atom, &self.tab.doc),
            Action::PinHydrogen(donor) => return dialog.pick_hydrogen(donor, &self.tab.doc),
            Action::UnpinHydrogen(index) => return dialog.unpin_hydrogen(index, &self.tab.doc),
            Action::PinTransfer(donor, acceptor) => {
                if dialog.pinnable() {
                    dialog.pin_transfer(donor, acceptor, &self.tab.doc);
                }
            }
            Action::Remapped(id, seq, result) if id == dialog.id => {
                return dialog.remapped(seq, result, &self.tab.doc);
            }
            Action::Remapped(..) => {}
            Action::ReplaceImported => return dialog.imported(true, &self.tab.doc),
            Action::KeepImported => return dialog.imported(false, &self.tab.doc),
            Action::Charge(index, value) => {
                if let Some(input) = dialog.inputs.get_mut(index) {
                    input.charge = value;
                }
            }
            Action::Unpaired(index, value) => {
                if let Some(input) = dialog.inputs.get_mut(index) {
                    input.unpaired = value;
                }
            }
            Action::PathPoints(value) => dialog.path_points = value,
            Action::EditSpecies => dialog.edit_species = !dialog.edit_species,
            Action::Advanced => dialog.advanced = !dialog.advanced,
            Action::EditMap => {
                if dialog.detached_map || matches!(dialog.mapping, Mapping::Finding) {
                    return Task::none();
                }
                let arrow = dialog.arrow;
                // Scheme reviews map an isolated step. The drawing editor's
                // freshness check covers the full document, so Auto-map must
                // create its proposal there after this handoff.
                let proposal = if dialog.scheme.is_some() || !dialog.pins.released.is_empty() {
                    None
                } else {
                    dialog.mapping.proposal().cloned()
                };
                if dialog.scheme.is_some() {
                    let _ = self.xtb_scheme_action(scheme::Action::Cancel);
                }
                self.tab.xtb.ts_review = None;
                return self.open_reaction_map(arrow, proposal);
            }
            Action::SkipBarrier => {
                if !dialog.detached_map {
                    return Task::none();
                }
                let Some((index, _)) = dialog.scheme else {
                    return Task::none();
                };
                self.tab.xtb.ts_review = None;
                return self.xtb_scheme_skip_barrier(index);
            }
            Action::Scan => {
                if dialog.scan_ready() != Some(Ok(()))
                    || Use::Scan.refusal(method).is_some()
                    || !self.xtb_can_start()
                {
                    return Task::none();
                }
                if let Some(dialog) = self.tab.xtb.ts_review.take() {
                    return crate::app::focus_drawing().chain(self.xtb_review_scan(dialog));
                }
            }
            Action::Accept => {
                let task = if dialog.mode == Mode::Energy || dialog.energy_only() {
                    Use::Energy
                } else {
                    Use::Barrier
                };
                let refused = dialog.scheme.is_none()
                    && dialog.retry.is_none()
                    && task.refusal(method).is_some();
                if refused
                    || dialog.validate().is_err()
                    || (dialog.scheme.is_none() && !self.xtb_can_start())
                {
                    return Task::none();
                }
                if let Some(dialog) = self.tab.xtb.ts_review.take() {
                    return crate::app::focus_drawing().chain(self.xtb_review_run(dialog, true));
                }
            }
        }
        Task::none()
    }

    /// Write the reviewed map to the drawing, as Run does, then scan its forming bonds
    /// with the reviewed species charges.
    fn xtb_review_scan(&mut self, dialog: Dialog) -> Task<Message> {
        let arrow = dialog.arrow;
        let charges = scan_charges(&dialog);
        let candidate =
            dialog
                .detached(&self.tab.doc)
                .and_then(|source| match dialog.mapping.proposal() {
                    Some(proposal) => proposal.apply(&source, true).map(Some),
                    None => Ok(match source {
                        Cow::Owned(candidate) => Some(candidate),
                        Cow::Borrowed(_) => None,
                    }),
                });
        match candidate {
            Ok(Some(candidate)) => {
                if let Err(error) = self.try_replace_document(candidate, vec![arrow]) {
                    return self.review_error(error);
                }
            }
            Ok(None) => self.tab.selected = vec![arrow],
            Err(error) => return self.review_error(error),
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        return self.xtb_scan_begin(arrow, charges);
        #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
        {
            let _ = charges;
            Task::none()
        }
    }

    /// `shown`: the user ran it from the sheet, rather than it starting directly.
    fn xtb_review_run(&mut self, dialog: Dialog, shown: bool) -> Task<Message> {
        let species = match dialog.validate() {
            Ok(species) => species,
            Err(error) => return self.review_error(error),
        };
        let arrow = dialog.arrow;
        if let Some((index, source)) = &dialog.scheme {
            let input = (|| {
                let images = dialog.images()?;
                let plan = dialog.plan.as_ref().map_err(ToString::to_string)?;
                let start = species::ts_state(&species, plan.start)?;
                let proposal = dialog.mapping.proposal();
                let document = match proposal {
                    Some(proposal) => proposal.apply(&*dialog.detached(source)?, true)?,
                    None => source.as_ref().clone(),
                };
                Ok(scheme::run::TsInput {
                    document,
                    plan: plan.clone(),
                    images,
                    charge: start.0,
                    multiplicity: start.1,
                    automatic: proposal.is_some(),
                })
            })();
            return self.xtb_scheme_reviewed(*index, input);
        }
        // Energy alone needs no map, so it writes none.
        let energy_only = dialog.energy_only();
        let energy_alone = dialog.energy_alone();
        let proposal = dialog.mapping.proposal().filter(|_| !energy_alone);
        // The map a rerun will rebuild, remembered (or refreshed). A barrier
        // run writes the map it used. Energy alone writes none, so a rerun
        // finds the map the sheet opened with: the drawing's, or the
        // automatic one.
        let key = (dialog.mode == Mode::TransitionState || energy_alone)
            .then(|| {
                let (source, mapping) = if energy_alone {
                    let opened = dialog.pins.original.as_ref().unwrap_or(&dialog.mapping);
                    (with_roles(&self.tab.doc, arrow).ok()?, opened)
                } else {
                    (dialog.detached(&self.tab.doc).ok()?, &dialog.mapping)
                };
                let doc = match mapping.proposal() {
                    Some(proposal) => proposal.apply(&source, true).ok()?,
                    None => source.into_owned(),
                };
                let pins: &[_] = if energy_alone {
                    &[]
                } else {
                    &dialog.pins.hydrogens
                };
                map_key(&doc, arrow, pins)
            })
            .flatten();
        // Energy alone adds only inferred roles, without any pin edits.
        let source = if energy_alone {
            with_roles(&self.tab.doc, arrow).map_err(str::to_owned)
        } else {
            dialog.detached(&self.tab.doc)
        };
        let result = source.and_then(|source| {
            if let Some(proposal) = proposal {
                proposal.apply(&source, true).map(Some)
            } else {
                Ok(match source {
                    Cow::Owned(candidate) => Some(candidate),
                    Cow::Borrowed(_) => None,
                })
            }
        });
        let candidate = match result {
            Ok(candidate) => candidate,
            Err(error) => return self.review_error(error),
        };
        if let Some(candidate) = candidate {
            if let Err(error) = self.try_replace_document(candidate, vec![arrow]) {
                return self.review_error(error);
            }
        } else {
            self.tab.selected = vec![arrow];
        }
        let scope = (self.tab.file_epoch, arrow);
        if proposal.is_some()
            && let Ok(plan) = &dialog.plan
        {
            self.tab.xtb.ts_card.accept_automatic_map(scope, plan);
        }
        // Only a barrier run reviews the bonds a search would change; an
        // energy-only run is remembered apart.
        // A direct run of a fully pinned map was never reviewed, so it is
        // remembered only when the sheet was shown or the map already was.
        if let Some(key) =
            key.filter(|_| shown || dialog.reviewed || (energy_alone && dialog.energy_accepted))
        {
            self.tab
                .xtb
                .ts_card
                .accept_reviewed_map(scope, key, energy_alone);
        }
        match dialog.mode {
            Mode::TransitionState if !energy_only => {
                // A rerun of this reaction starts from the same hydrogen pins.
                self.tab
                    .xtb
                    .ts_card
                    .keep_hydrogen_pins(scope, dialog.pins.hydrogens.clone());
                let Ok(images) = dialog.images() else {
                    return Task::none();
                };
                let Ok(plan) = dialog.plan else {
                    return Task::none();
                };
                let (charge, multiplicity) = match species::ts_state(&species, plan.start) {
                    Ok(start) => start,
                    Err(error) => return self.review_error(error),
                };
                let unpaired = multiplicity - 1;
                // 2→2 starts from the two reactants' optimized geometries,
                // which also give the separated-species energies.
                if plan.shape == (2, 2) && !matches!(dialog.retry, Some(Retry::Gxtb(_))) {
                    let (free_energy, retry) = (dialog.free_energy, dialog.retry);
                    let task = if free_energy {
                        CalcTask::OptFreq
                    } else {
                        CalcTask::Optimize
                    };
                    let search = move |app: &mut App| {
                        app.xtb_ts_begin(
                            arrow,
                            plan,
                            images,
                            (charge, unpaired),
                            (free_energy, None),
                            retry,
                        )
                    };
                    let level = self.xtb_level();
                    return self.xtb_reaction_energy_begin_at_level(
                        arrow,
                        species,
                        task,
                        None,
                        level,
                        (None, Some(Box::new(search))),
                    );
                }
                self.xtb_ts_begin(
                    arrow,
                    plan,
                    images,
                    (charge, unpaired),
                    (
                        dialog.free_energy,
                        dialog.energy_fallback.then_some(species),
                    ),
                    dialog.retry,
                )
            }
            Mode::TransitionState | Mode::Energy => {
                let refusal = if energy_only {
                    dialog.plan.as_ref().err().map(ToString::to_string)
                } else {
                    dialog.barrier_refusal()
                };
                self.xtb_reaction_energy_begin(arrow, species, dialog.task, refusal)
            }
        }
    }
}

#[cfg(test)]
mod tests;
