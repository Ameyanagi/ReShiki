//! Chemical composition and electronic settings from the species drawings.
use super::super::energy::Species;
use super::super::scheme::plan::{HYDROGEN, addition_note, hydrogen_drawing};
use crate::app::xtb::state;
use reshiki::chemistry::{ELEMENTS, document as chemistry};
use reshiki::document::Document;
use reshiki::reactions::ts_plan::{self, Side, TsPlan, TsPlanError};
use reshiki::reactions::{self, Participant, Reaction};
use std::collections::{BTreeMap, HashSet};

pub(in crate::app::xtb::ts) type Counts = BTreeMap<(u8, u16), i64>;

pub(super) struct Input {
    pub label: String,
    pub charge: String,
    pub unpaired: String,
    counts: Counts,
    species: Species,
}

fn counts(doc: &Document, ids: &[u64]) -> Result<Counts, String> {
    let drawing = reshiki::editing::selection(doc, ids);
    let prepared = chemistry::prepare(&drawing).map_err(|error| error.to_string())?;
    prepared_counts(&prepared)
}

/// Atom/isotope counts include both bracket and implicit hydrogens. Shared
/// with scheme balancing so both calculation paths use identical chemistry.
pub(in crate::app::xtb::ts) fn prepared_counts(
    prepared: &chemistry::Molecule,
) -> Result<Counts, String> {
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

pub(in crate::app::xtb::ts) fn symbol((element, isotope): (u8, u16)) -> String {
    let element = ELEMENTS.get(usize::from(element)).map_or("?", |e| e.symbol);
    if isotope == 0 {
        element.into()
    } else {
        format!("[{isotope}{element}]")
    }
}

pub(in crate::app::xtb::ts) fn formula(counts: &Counts) -> String {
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

pub(super) fn species_formula(doc: &Document, atoms: &[u64]) -> Option<String> {
    counts(doc, atoms).ok().map(|counts| formula(&counts))
}

pub(in crate::app::xtb::ts) fn check_reaction_endpoints(
    doc: &Document,
    reaction: &Reaction,
) -> Result<(), String> {
    let endpoints: HashSet<_> = reaction
        .reactants
        .iter()
        .chain(&reaction.products)
        .flat_map(|participant| participant.atoms.iter().copied())
        .collect();
    let drawn_transition_state = doc.bonds.iter().any(|bond| {
        if !endpoints.contains(&bond.a) || !endpoints.contains(&bond.b) {
            return false;
        }
        // A dashed coordination bond can be chemical. The ‡ bracket
        // distinguishes the drawing convention for a forming or breaking bond.
        bond.order == 7
            || (bond.is_dative()
                && bond.base_display() == "dashed"
                && doc.graphics.iter().any(|graphic| {
                    if !graphic.kind.brackets() || graphic.superscript.as_deref() != Some("‡") {
                        return false;
                    }
                    let (lo, hi) = graphic.shape_bounds();
                    [bond.a, bond.b].into_iter().all(|id| {
                        doc.atom(id).is_some_and(|atom| {
                            (lo.x..=hi.x).contains(&atom.position.x)
                                && (lo.y..=hi.y).contains(&atom.position.y)
                        })
                    })
                }))
    });
    if drawn_transition_state {
        return Err(
            "An endpoint looks like a transition-state drawing. Assign reactants and products."
                .into(),
        );
    }
    Ok(())
}

fn side(doc: &Document, participants: &[Participant], product: bool) -> Result<Vec<Input>, String> {
    let mut inputs = Vec::new();
    let mut seen = HashSet::new();
    let role = if product { "Product" } else { "Reactant" };
    for participant in participants {
        let selected: HashSet<_> = participant.atoms.iter().copied().collect();
        let molecules = reactions::molecules(doc, &participant.atoms);
        if molecules.is_empty()
            || !reactions::whole_molecules(doc, &selected)
            || molecules.iter().map(Vec::len).sum::<usize>() != participant.atoms.len()
            || !participant.atoms.iter().all(|id| seen.insert(*id))
        {
            return Err(format!("Assign complete molecules to the {role} role"));
        }
        for atoms in molecules {
            let counts = counts(doc, &atoms)?;
            let first = *atoms.first().ok_or("A reaction species has no atoms")?;
            let (charge, multiplicity) = reshiki::science::drawn_state(doc, first);
            let coefficient = u32::from(participant.coefficient);
            let formula = formula(&counts);
            let label = if coefficient == 1 {
                formula
            } else {
                format!("{coefficient} × {formula}")
            };
            inputs.push(Input {
                label: format!("{role} {} · {label}", inputs.len() + 1),
                charge: charge.to_string(),
                unpaired: multiplicity.saturating_sub(1).to_string(),
                counts,
                species: Species {
                    atoms,
                    coefficient,
                    product,
                    charge,
                    multiplicity,
                },
            });
        }
    }
    Ok(inputs)
}

pub(super) fn inputs(
    doc: &Document,
    reaction: &Reaction,
) -> Result<(Vec<Input>, (usize, usize)), String> {
    check_reaction_endpoints(doc, reaction)?;
    let mut left = side(doc, &reaction.reactants, false)?;
    let right = side(doc, &reaction.products, true)?;
    let reactants = left.len();
    let products = right.len();
    left.extend(right);
    if let Some(coefficient) = hydrogen_coefficient(doc, reaction, &left) {
        let mut drawing = Document::default();
        let ids = hydrogen_drawing(&mut drawing)?;
        left.insert(
            reactants,
            Input {
                label: if coefficient == 1 {
                    HYDROGEN.into()
                } else {
                    format!("{coefficient} {HYDROGEN}")
                },
                charge: "0".into(),
                unpaired: "0".into(),
                counts: counts(&drawing, &ids)?,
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

pub(super) fn added_hydrogen(inputs: &[Input]) -> Option<u32> {
    inputs
        .iter()
        .find(|input| input.species.atoms.is_empty())
        .map(|input| input.species.coefficient)
}

pub(super) fn review_plan(
    doc: &Document,
    arrow: u64,
    inputs: &[Input],
) -> Result<TsPlan, TsPlanError> {
    let Some(coefficient) = added_hydrogen(inputs) else {
        return ts_plan::plan_for_review(doc, arrow);
    };
    let reactants = inputs.iter().filter(|input| !input.species.product).count();
    let products = inputs.len() - reactants;
    if coefficient != 1 || (reactants, products) != (2, 1) {
        return Err(TsPlanError::Shape {
            reactants,
            products,
        });
    }
    let mut calculation = doc.clone();
    let atoms = hydrogen_drawing(&mut calculation).map_err(TsPlanError::Unsupported)?;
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

pub(in crate::app::xtb::ts) const CATALYST_NOTE: &str = "Barrier needs the catalyst in the drawing";
pub(in crate::app::xtb::ts) const ELEMENTARY_STEPS_NOTE: &str =
    "Barrier needs explicit elementary steps";

pub(super) fn barrier_note(
    doc: &Document,
    inputs: &[Input],
    plan: &Result<TsPlan, TsPlanError>,
) -> Option<&'static str> {
    if matches!(plan, Err(TsPlanError::Shape { .. }))
        && inputs.iter().any(|input| {
            let species = &input.species;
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
        || inputs.iter().any(|input| {
            input
                .counts
                .keys()
                .any(|&(number, _)| reshiki_geometry::is_metal_atomic_number(u32::from(number)))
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
            .iter()
            .filter(|input| input.species.product == product)
            .flat_map(|input| &input.species.atoms)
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

pub(super) fn hydrogen_conditions<'a>(
    doc: &'a Document,
    reaction: &'a Reaction,
) -> impl Iterator<Item = Option<u32>> + 'a {
    reactions::condition_text(doc, reaction)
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
    let (atoms, charge) = difference(inputs.iter().map(|input| (input, input.species.charge)));
    let count = atoms.get(&(1, 0)).copied()?;
    let coefficient = u32::try_from(count / 2).ok()?;
    (charge == 0
        && count > 0
        && count % 2 == 0
        && atoms.len() == 1
        && specified.is_none_or(|specified| specified == coefficient))
    .then_some(coefficient)
}

fn condition_parts(text: &str) -> impl Iterator<Item = &str> {
    text.split([',', ';', '\n'])
        .map(str::trim)
        .filter(|part| !part.is_empty() && *part != "+")
}

fn hydrogen_token(part: &str) -> Option<Option<u32>> {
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

/// Match the planner's molecular shape without requiring a map or preparing
/// chemistry. One role participant can contain several disconnected species.
pub(super) fn shape(doc: &Document, reaction: &Reaction) -> Result<(usize, usize), ()> {
    let count = |participants: &[Participant]| {
        let ids: Vec<_> = participants
            .iter()
            .flat_map(|participant| participant.atoms.iter().copied())
            .collect();
        let selected: HashSet<_> = ids.iter().copied().collect();
        let molecules = reactions::molecules(doc, &ids);
        (reactions::whole_molecules(doc, &selected)
            && molecules.iter().map(Vec::len).sum::<usize>() == ids.len())
        .then_some(molecules.len())
        .ok_or(())
    };
    Ok((count(&reaction.reactants)?, count(&reaction.products)?))
}

pub(super) fn ignored(
    doc: &Document,
    reaction: &Reaction,
    hydrogen: Option<u32>,
) -> Option<String> {
    let mut labels: Vec<_> = reaction
        .agents
        .iter()
        .enumerate()
        .map(|(index, reagent)| {
            counts(doc, &reagent.atoms)
                .map(|counts| formula(&counts))
                .unwrap_or_else(|_| format!("Reagent {}", index + 1))
        })
        .collect();
    labels.extend(reactions::condition_text(doc, reaction).filter_map(|text| {
        let text = if hydrogen.is_some() {
            condition_parts(text)
                .filter_map(|part| {
                    // Keep slashes inside other conditions, such as Pd/C.
                    let rest = part
                        .split('/')
                        .filter(|item| hydrogen_token(item).is_none())
                        .collect::<Vec<_>>()
                        .join("/");
                    let rest = rest.trim();
                    (!rest.is_empty()).then(|| rest.to_owned())
                })
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        (!text.is_empty() && text != "+").then_some(text)
    }));
    let note = hydrogen.map(|coefficient| addition_note(HYDROGEN, coefficient));
    let ignored = (!labels.is_empty())
        .then(|| format!("Ignored: reagents and conditions · {}", labels.join(" · ")));
    let combined = note.into_iter().chain(ignored).collect::<Vec<_>>();
    (!combined.is_empty()).then(|| combined.join("\n"))
}

fn count_label(count: i64) -> String {
    match count.unsigned_abs() {
        1 => "one".into(),
        count => count.to_string(),
    }
}

fn imbalance(atoms: Counts, charge: i64) -> Option<String> {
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

pub(super) fn validate(inputs: &[Input]) -> Result<Vec<Species>, String> {
    let mut species = Vec::with_capacity(inputs.len());
    for input in inputs {
        let mut item = input.species.clone();
        item.charge = input
            .charge
            .trim()
            .replace('−', "-")
            .parse()
            .map_err(|_| format!("{} needs a whole-number charge", input.label))?;
        if item.atoms.is_empty() && (item.charge != 0 || input.unpaired.trim() != "0") {
            return Err("Added H₂ must be neutral and closed-shell".into());
        }
        species.push(item);
    }
    let (atoms, total_charge) = difference(
        inputs
            .iter()
            .zip(&species)
            .map(|(input, item)| (input, item.charge)),
    );
    if let Some(error) = imbalance(atoms, total_charge) {
        return Err(error);
    }
    for (input, item) in inputs.iter().zip(&mut species) {
        item.multiplicity = input
            .unpaired
            .trim()
            .parse::<u32>()
            .ok()
            .and_then(|unpaired| unpaired.checked_add(1))
            .ok_or_else(|| {
                format!(
                    "{} needs a nonnegative whole-number count of unpaired electrons",
                    input.label
                )
            })?;
        let protons = input
            .counts
            .iter()
            .map(|(&(element, _), &count)| i64::from(element) * count)
            .sum::<i64>();
        let protons = u32::try_from(protons).map_err(|_| "The molecule has too many electrons")?;
        state::electrons(protons, item.charge, item.multiplicity - 1)
            .map_err(|error| format!("{} · {error}", input.label))?;
    }
    Ok(species)
}

fn difference<'a>(inputs: impl Iterator<Item = (&'a Input, i32)>) -> (Counts, i64) {
    let mut atoms = Counts::new();
    let mut charge = 0;
    for (input, reviewed_charge) in inputs {
        let item = &input.species;
        let coefficient = i64::from(item.coefficient) * if item.product { 1 } else { -1 };
        charge += coefficient * i64::from(reviewed_charge);
        for (&atom, &count) in &input.counts {
            *atoms.entry(atom).or_default() += coefficient * count;
        }
    }
    atoms.retain(|_, count| *count != 0);
    (atoms, charge)
}

/// The TS calculation follows one spin surface. Two fragments can couple
/// to any spin from their difference to their sum in integer steps.
pub(super) fn ts_state(species: &[Species], start: Side) -> Result<&Species, String> {
    let product = start == Side::Product;
    let start = species
        .iter()
        .find(|item| item.product == product)
        .ok_or("The reaction drawing changed")?;
    let mut fragments = species
        .iter()
        .filter(|item| item.product != product)
        .map(|item| u64::from(item.multiplicity - 1));
    let first = fragments.next().ok_or("The reaction drawing changed")?;
    let second = fragments.next().unwrap_or(0);
    let spin = u64::from(start.multiplicity - 1);
    let maximum = first + second;
    if !(first.abs_diff(second)..=maximum).contains(&spin) || !(maximum - spin).is_multiple_of(2) {
        return Err(
            "The reviewed unpaired electron counts cannot share one spin state along the reaction path"
                .into(),
        );
    }
    Ok(start)
}
