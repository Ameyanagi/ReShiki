//! Chemical composition, balance and electronic state shared by reaction review and inspection.
use super::ts_plan::{self, Ambiguity, Side, TsPlan, TsPlanError};
use super::{Participant, Reaction, Role, molecules, whole_molecules};
use crate::chemistry::{ELEMENTS, document as chemistry};
use crate::document::{Document, Point};
use reshiki_qcdata::MAX_TS_IMAGES;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

mod arrow;
#[doc(hidden)]
pub mod hydrogen;
#[doc(hidden)]
pub mod scheme;
#[doc(hidden)]
pub mod sheet;
#[doc(hidden)]
pub mod species;
#[doc(hidden)]
pub use arrow::{
    Candidate, Card, Choices, Review, ReviewedArrow, Search, accept, barrier_available,
    proposal_needs_review, review,
};

#[cfg(test)]
mod tests;

pub const HYDROGEN: &str = "H₂";
const COEFFICIENT_NOTE: &str = "Expand coefficients to review a one-to-one atom map";
pub const SHAPE_NOTE: &str = "Transition-state search handles 1→1, 1→2, 2→1 and 2→2 reactions. Reaction energy works for any stoichiometry.";
pub const NO_CHANGE_NOTE: &str = "No bond changes. Pick one pair. ReShiki matches the rest.";
pub const DEFAULT_PATH_POINTS: &str = "15";
pub const MIN_PATH_POINTS: usize = 10;
pub const HYDROGEN_CHOICE_NOTE: &str =
    "Two ways fit. Click the amber H, then the atom that gets it.";

pub fn path_images(points: &str) -> Result<usize, String> {
    points
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|points| (MIN_PATH_POINTS..=MAX_TS_IMAGES).contains(points))
        .ok_or_else(|| {
            format!("Enter a whole number from {MIN_PATH_POINTS} to {MAX_TS_IMAGES} for the path points.")
        })
}

pub fn addition_note(label: &str, coefficient: u32) -> String {
    if coefficient == 1 {
        format!("Balanced by adding {label}")
    } else {
        format!("Balanced by adding {coefficient} {label}")
    }
}

pub fn hydrogen_note(ambiguity: Ambiguity) -> &'static str {
    match ambiguity {
        Ambiguity::NearTie => HYDROGEN_CHOICE_NOTE,
        Ambiguity::TooMany => "Too many ways to check. Pin the H that moves.",
    }
}

/// Supply inferred or projected roles on a copy for mapping and planning.
/// Both arrows surrounding a drawn TS use the incoming arrow's ID in this copy.
pub fn with_roles(doc: &Document, arrow: u64) -> Result<Cow<'_, Document>, &'static str> {
    role_source(doc, arrow).map(|(source, _)| source)
}

fn role_source(doc: &Document, arrow: u64) -> Result<(Cow<'_, Document>, u64), &'static str> {
    let previews = super::Previews::new(doc);
    if let Some((copy, incoming)) = previews.projection(arrow)? {
        return Ok((Cow::Owned(copy), incoming));
    }
    if crate::reaction_mapping::reaction(doc, arrow).is_ok() {
        return Ok((Cow::Borrowed(doc), arrow));
    }
    let reaction = previews.raw(arrow)?;
    let mut candidate = doc.clone();
    candidate.reactions.push(reaction);
    Ok((Cow::Owned(candidate), arrow))
}

pub type Counts = BTreeMap<(u8, u16), i64>;

/// Atom/isotope counts include both bracket and implicit hydrogens. Shared
/// with scheme balancing so both calculation paths use identical chemistry.
pub fn prepared_counts(prepared: &chemistry::Molecule) -> Result<Counts, String> {
    let mut counts = Counts::new();
    for (atom, valence) in prepared
        .state
        .graph
        .atoms
        .iter()
        .zip(&prepared.state.valences)
    {
        if atom.atomic_number == 0 {
            return Err("Replace query atoms and R-groups with concrete atoms first".into());
        }
        *counts
            .entry((atom.atomic_number, atom.isotope))
            .or_default() += 1;
        let h = i64::from(atom.explicit_hydrogens) + i64::from(valence.implicit_hydrogens);
        if h > 0 {
            *counts.entry((1, 0)).or_default() += h;
        }
    }
    Ok(counts)
}

pub fn symbol((element, isotope): (u8, u16)) -> String {
    let element = ELEMENTS.get(usize::from(element)).map_or("?", |e| e.symbol);
    if isotope == 0 {
        element.into()
    } else {
        format!("[{isotope}{element}]")
    }
}

pub fn formula(counts: &Counts) -> String {
    let mut terms: Vec<_> = counts
        .iter()
        .map(|(&key, &count)| (key.0, symbol(key), count))
        .collect();
    let has_carbon = terms.iter().any(|(element, ..)| *element == 6);
    terms.sort_by_key(|(element, symbol, _)| {
        let rank = match (has_carbon, element) {
            (true, 6) => 0,
            (true, 1) => 1,
            _ => 2,
        };
        (rank, symbol.clone())
    });
    terms
        .into_iter()
        .map(|(_, symbol, count)| {
            if count == 1 {
                symbol
            } else {
                format!("{symbol}{count}")
            }
        })
        .collect()
}

/// Set atom counts as subscripts while retaining isotope numbers in brackets.
pub fn display_formula(formula: &str) -> String {
    let mut isotope = false;
    formula
        .chars()
        .map(|character| {
            match character {
                '[' => isotope = true,
                ']' => isotope = false,
                '0'..='9' if !isotope => {
                    return char::from_u32(character as u32 - '0' as u32 + '₀' as u32)
                        .unwrap_or(character);
                }
                _ => {}
            }
            character
        })
        .collect()
}

/// One connected molecule, with its electronic state and stoichiometric weight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Species {
    /// Empty for neutral H₂ supplied by the arrow conditions.
    pub atoms: Vec<u64>,
    pub coefficient: u32,
    pub product: bool,
    pub charge: i32,
    pub multiplicity: u32,
}

pub struct Input {
    pub counts: Counts,
    pub species: Species,
}

impl Input {
    pub fn label(&self, index: usize) -> String {
        let species = &self.species;
        let coefficient = species.coefficient;
        if species.atoms.is_empty() {
            return if coefficient == 1 {
                HYDROGEN.into()
            } else {
                format!("{coefficient} {HYDROGEN}")
            };
        }
        let formula = formula(&self.counts);
        let formula = if coefficient == 1 {
            formula
        } else {
            format!("{coefficient} × {formula}")
        };
        let role = if species.product {
            "Product"
        } else {
            "Reactant"
        };
        format!("{role} {} · {formula}", index + 1)
    }
}

/// The drawn molecules for one role. A participant may contain disconnected species.
pub fn side(doc: &Document, reaction: &Reaction, role: Role) -> Result<Vec<Input>, String> {
    let mut inputs = Vec::new();
    let mut seen = HashSet::new();
    let name = match role {
        Role::Reactant => "Reactant",
        Role::Product => "Product",
        Role::Agent => "Reagent",
    };
    for participant in reaction.participants(role) {
        let selected: HashSet<_> = participant.atoms.iter().copied().collect();
        let components = molecules(doc, &participant.atoms);
        if components.is_empty()
            || !whole_molecules(doc, &selected)
            || components.iter().map(Vec::len).sum::<usize>() != participant.atoms.len()
            || !participant.atoms.iter().all(|id| seen.insert(*id))
        {
            return Err(format!("Assign complete molecules to the {name} role"));
        }
        for atoms in components {
            let counts = counts(doc, &atoms)?;
            let first = *atoms.first().ok_or("A reaction species has no atoms")?;
            let (charge, multiplicity) = crate::science::drawn_state(doc, first);
            inputs.push(Input {
                counts,
                species: Species {
                    atoms,
                    coefficient: u32::from(participant.coefficient),
                    product: role == Role::Product,
                    charge,
                    multiplicity,
                },
            });
        }
    }
    Ok(inputs)
}

/// Calculation endpoints, including explicitly supplied H₂ when it balances the drawing.
pub fn inputs(doc: &Document, reaction: &Reaction) -> Result<(Vec<Input>, (usize, usize)), String> {
    let mut left = side(doc, reaction, Role::Reactant)?;
    let right = side(doc, reaction, Role::Product)?;
    let reactants = left.len();
    let products = right.len();
    left.extend(right);
    if let Some(coefficient) = hydrogen_coefficient(doc, reaction, &left) {
        left.insert(
            reactants,
            Input {
                counts: Counts::from([((1, 0), 2)]),
                species: Species {
                    atoms: vec![],
                    coefficient,
                    product: false,
                    charge: 0,
                    multiplicity: 1,
                },
            },
        );
    }
    let shape = (left.len() - products, products);
    Ok((left, shape))
}

/// The coefficient of calculation-only H₂ when it balances the drawn reaction.
pub fn balanced_hydrogen(doc: &Document, reaction: &Reaction) -> Option<u32> {
    hydrogen_conditions(doc, reaction).next()?;
    species::added_hydrogen(&species::inputs(doc, reaction).ok()?.0)
}

pub fn plan(
    doc: &Document,
    arrow: u64,
    added_hydrogen: Option<u32>,
    (reactants, products): (usize, usize),
) -> Result<TsPlan, TsPlanError> {
    let Some(coefficient) = added_hydrogen else {
        return ts_plan::plan_for_review(doc, arrow);
    };
    if coefficient != 1 || (reactants, products) != (2, 1) {
        return Err(TsPlanError::Shape {
            reactants,
            products,
        });
    }
    // Supply H₂ to the net reaction, leaving both drawn half-steps intact.
    let (mut calculation, arrow) = super::Previews::new(doc)
        .projection(arrow)
        .map_err(|error| TsPlanError::Mismatch(error.into()))?
        .unwrap_or_else(|| (doc.clone(), arrow));
    let atoms = draw_hydrogen(&mut calculation);
    let reaction = calculation
        .reactions
        .iter_mut()
        .find(|reaction| reaction.arrow == arrow)
        .ok_or(TsPlanError::NotReaction)?;
    reaction.reactants.push(Participant {
        atoms,
        coefficient: 1,
    });
    ts_plan::plan_for_review(&calculation, arrow)
}

pub fn draw_hydrogen(doc: &mut Document) -> Vec<u64> {
    let a = doc.add_atom("H", Point::default());
    let b = doc.add_atom("H", Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    vec![a, b]
}

pub const CATALYST_NOTE: &str = "Barrier needs the catalyst in the drawing";
pub const ELEMENTARY_STEPS_NOTE: &str = "Barrier needs explicit elementary steps";

pub fn barrier_note<'a>(
    doc: &Document,
    inputs: impl Iterator<Item = (&'a Counts, &'a Species)> + Clone,
    plan: &Result<TsPlan, TsPlanError>,
) -> Option<&'static str> {
    if matches!(plan, Err(TsPlanError::Shape { .. }))
        && inputs.clone().any(|(_, species)| {
            !species.product
                && (species.atoms.is_empty() || ts_plan::is_dihydrogen(doc, &species.atoms))
        })
    {
        return Some(ELEMENTARY_STEPS_NOTE);
    }
    let plan = plan.as_ref().ok()?;
    let [a, b] = plan.dihydrogen.as_ref()?.assignments.as_slice() else {
        return None;
    };
    if plan.shape != (2, 1)
        || plan.form.len() != 1
        || plan.break_.len() != 2
        || !plan.hydrogen_moves.is_empty()
        || a.product_site == b.product_site
        || inputs.clone().any(|(counts, _)| {
            counts
                .keys()
                .any(|&(number, _)| reshiki_qcdata::is_metal_atomic_number(u32::from(number)))
        })
    {
        return None;
    }
    let a = doc.atom(a.product_site)?;
    let b = doc.atom(b.product_site)?;
    if !matches!(
        (a.element.as_str(), b.element.as_str()),
        ("C", "C" | "O") | ("O", "C")
    ) {
        return None;
    }
    let bond = (a.map_num.min(b.map_num), a.map_num.max(b.map_num));
    // A catalyst has to participate in the modeled endpoints. Agents and
    // text conditions are outside the gas-phase path.
    let heavy_bonds = |product| {
        let atoms: BTreeMap<_, _> = inputs
            .clone()
            .filter(|(_, species)| species.product == product)
            .flat_map(|(_, species)| &species.atoms)
            .filter_map(|id| doc.atom(*id).filter(|atom| atom.element != "H"))
            .map(|atom| (atom.id, atom.map_num))
            .collect();
        doc.bonds
            .iter()
            .filter_map(|bond| {
                let (&a, &b) = (atoms.get(&bond.a)?, atoms.get(&bond.b)?);
                Some(((a.min(b), a.max(b)), bond.order))
            })
            .collect::<BTreeMap<_, _>>()
    };
    let mut reactant_bonds = heavy_bonds(false);
    let mut product_bonds = heavy_bonds(true);
    (reactant_bonds.remove(&bond) == Some(2)
        && product_bonds.remove(&bond) == Some(1)
        && reactant_bonds == product_bonds)
        .then_some(CATALYST_NOTE)
}

pub fn counts(doc: &Document, ids: &[u64]) -> Result<Counts, String> {
    let drawing = crate::editing::selection(doc, ids);
    let prepared = chemistry::prepare(&drawing).map_err(|error| error.to_string())?;
    prepared_counts(&prepared)
}

pub fn species_formula(doc: &Document, atoms: &[u64]) -> Option<String> {
    counts(doc, atoms).ok().map(|counts| formula(&counts))
}

pub fn hydrogen_conditions<'a>(
    doc: &'a Document,
    reaction: &'a Reaction,
) -> impl Iterator<Item = Option<u32>> + 'a {
    super::calculation_condition_text(doc, reaction)
        .flat_map(condition_parts)
        .flat_map(|part| part.split('/'))
        .filter_map(hydrogen_token)
}

fn hydrogen_coefficient(doc: &Document, reaction: &Reaction, inputs: &[Input]) -> Option<u32> {
    let mut amounts = hydrogen_conditions(doc, reaction);
    let specified = amounts.next()?;
    if amounts.next().is_some() {
        return None;
    }
    let (atoms, charge) = difference(inputs.iter().map(|input| (&input.counts, &input.species)));
    let count = atoms.get(&(1, 0)).copied()?;
    let coefficient = u32::try_from(count / 2).ok()?;
    (charge == 0
        && count > 0
        && count % 2 == 0
        && atoms.len() == 1
        && specified.is_none_or(|specified| specified == coefficient))
    .then_some(coefficient)
}

pub fn condition_parts(text: &str) -> impl Iterator<Item = &str> {
    text.split([',', ';', '\n'])
        .map(str::trim)
        .filter(|part| !part.is_empty() && *part != "+")
}

pub fn hydrogen_token(part: &str) -> Option<Option<u32>> {
    let part = part.trim();
    let digits = part.bytes().take_while(u8::is_ascii_digit).count();
    let (count, gas) = part.split_at(digits);
    let gas = gas.trim_start();
    // A pressure unit before H₂ makes the leading number a pressure.
    let (count, gas) = match gas.split_once(char::is_whitespace) {
        Some(("atm" | "bar", rest)) if !count.is_empty() => ("", rest.trim_start()),
        _ => (count, gas),
    };
    let tail = gas
        .strip_prefix("H2")
        .or_else(|| gas.strip_prefix(HYDROGEN))?;
    if !tail.is_empty() && !tail.starts_with(['(', '[']) && !tail.starts_with(char::is_whitespace) {
        return None;
    }
    // The bracketed supply or pressure belongs to the H₂ condition.
    let tail = tail.trim_start();
    if !matches!(tail, "" | "gas" | "balloon")
        && !tail.starts_with(['(', '['])
        && !tail.starts_with(|c: char| c.is_ascii_digit())
    {
        return None;
    }
    if count.is_empty() {
        Some(None)
    } else {
        Some(Some(count.parse().ok()?))
    }
}

fn count_label(count: i64) -> String {
    match count.unsigned_abs() {
        1 => "one".into(),
        count => count.to_string(),
    }
}

pub fn imbalance(atoms: Counts, charge: i64) -> Option<String> {
    let mut differences: Vec<_> = atoms
        .into_iter()
        .filter(|(_, count)| *count != 0)
        .map(|(key, count)| {
            let relation = if count > 0 { "more" } else { "fewer" };
            format!("{} {relation} {}", count_label(count), symbol(key))
        })
        .collect();
    if charge != 0 {
        let sign = if charge < 0 { '−' } else { '+' };
        differences.push(format!("charge {sign}{}", charge.unsigned_abs()));
    }
    let last = differences.pop()?;
    let details = if differences.is_empty() {
        last
    } else {
        format!("{} and {last}", differences.join(", "))
    };
    Some(format!("Products have {details} relative to reactants"))
}

pub fn difference<'a>(inputs: impl Iterator<Item = (&'a Counts, &'a Species)>) -> (Counts, i64) {
    let mut atoms = Counts::new();
    let mut charge = 0;
    for (counts, item) in inputs {
        let coefficient = i64::from(item.coefficient) * if item.product { 1 } else { -1 };
        charge += coefficient * i64::from(item.charge);
        for (&atom, &count) in counts {
            *atoms.entry(atom).or_default() += coefficient * count;
        }
    }
    atoms.retain(|_, count| *count != 0);
    (atoms, charge)
}

pub fn check_electrons(counts: &Counts, species: &Species) -> Result<(), String> {
    let protons = counts
        .iter()
        .map(|(&(element, _), &count)| i64::from(element) * count)
        .sum::<i64>();
    let protons = u32::try_from(protons).map_err(|_| "The molecule has too many electrons")?;
    electrons(protons, species.charge, species.multiplicity - 1).map(|_| ())
}

/// The TS calculation follows one spin surface. Two fragments can couple
/// to any spin from their difference to their sum in integer steps.
/// The search's charge and multiplicity: the start side's species together,
/// in the lowest spin state both sides can share.
pub fn ts_state(species: &[Species], start: Side) -> Result<(i32, u32), String> {
    let product = start == Side::Product;
    let spins = |product: bool| {
        let mut fragments = species
            .iter()
            .filter(|item| item.product == product)
            .map(|item| u64::from(item.multiplicity - 1));
        let first = fragments.next()?;
        let second = fragments.next().unwrap_or(0);
        Some(first.abs_diff(second)..=first + second)
    };
    let (Some(start_spins), Some(other)) = (spins(product), spins(!product)) else {
        return Err("The reaction drawing changed".into());
    };
    let spin = start_spins
        .step_by(2)
        .find(|spin| other.contains(spin) && (other.end() - spin).is_multiple_of(2))
        .ok_or(
            "The reviewed unpaired electron counts cannot share one spin state along the reaction path",
        )?;
    let charge = species
        .iter()
        .filter(|item| item.product == product)
        .map(|item| item.charge)
        .sum();
    Ok((charge, spin as u32 + 1))
}

/// A 2→2 search starts from the reactants' encounter complex, placed along
/// a bond forming between them or a hydrogen moving from one to the other.
/// An atom in neither reactant, such as an added hydrogen, may join them.
pub fn check_joined(plan: &TsPlan, species: &[Species]) -> Result<(), String> {
    let molecule = |id| {
        species
            .iter()
            .position(|item| !item.product && item.atoms.contains(&id))
    };
    let joined = plan.shape != (2, 2)
        || plan.form.iter().chain(&plan.hydrogen_moves).any(|&(a, b)| {
            match (molecule(a), molecule(b)) {
                (Some(a), Some(b)) => a != b,
                _ => true,
            }
        });
    joined
        .then_some(())
        .ok_or_else(|| "A 2→2 search needs a bond forming between the two reactants".into())
}

/// The live check under Charge: "94 electrons · multiplicity 1", or why the
/// numbers cannot describe a molecule with `protons`.
pub fn electrons(protons: u32, charge: i32, unpaired: u32) -> Result<String, String> {
    let count = i64::from(protons) - i64::from(charge);
    if count < 0 {
        return Err("The charge leaves fewer than zero electrons".into());
    }
    if i64::from(unpaired) > count {
        return Err(format!("Unpaired electrons must be between 0 and {count}"));
    }
    if (count - i64::from(unpaired)) % 2 != 0 {
        return Err(if count % 2 != 0 {
            "Odd electron count needs an odd number of unpaired electrons".into()
        } else {
            "Even electron count needs an even number of unpaired electrons".into()
        });
    }
    Ok(format!(
        "{count} electron{} · multiplicity {}",
        if count == 1 { "" } else { "s" },
        u64::from(unpaired) + 1
    ))
}
