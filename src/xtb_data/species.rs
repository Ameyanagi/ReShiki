//! Drawn species labels, composition and isolated calculation inputs.
use crate::{
    chemistry::{ELEMENTS, document as chemistry},
    document::Document,
};
use std::collections::BTreeMap;

pub type Counts = BTreeMap<(u8, u16), i64>;

/// One connected molecule, with its reviewed electronic state. Coefficients
/// weight the final sum and never make a multi-molecule calculation input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Species {
    /// Empty for neutral H₂ supplied by the arrow conditions.
    pub atoms: Vec<u64>,
    pub coefficient: u32,
    pub product: bool,
    pub charge: i32,
    pub multiplicity: u32,
}

pub fn counts(doc: &Document, ids: &[u64]) -> Result<Counts, String> {
    let drawing = crate::editing::selection(doc, ids);
    let prepared = chemistry::prepare(&drawing).map_err(|error| error.to_string())?;
    prepared_counts(&prepared)
}

pub fn species_formula(doc: &Document, atoms: &[u64]) -> Option<String> {
    counts(doc, atoms).ok().map(|counts| formula(&counts))
}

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

pub fn compound_label<'a>(doc: &'a Document, atoms: &[u64]) -> Option<&'a str> {
    crate::compound_numbers::label(doc, atoms)
        .and_then(|label| {
            doc.annotations
                .iter()
                .find(|annotation| annotation.id == label.annotation)
        })
        .and_then(|label| nonempty(&label.text))
}

pub fn authored_molecule_name<'a>(doc: &'a Document, atoms: &[u64]) -> Option<&'a str> {
    crate::linked_properties::caption(doc, atoms)
        .and_then(|link| nonempty(&link.custom_name))
        .or_else(|| crate::molecule_names::label(doc, atoms).and_then(|name| nonempty(&name.text)))
}

pub fn molecule_name<'a>(doc: &'a Document, atoms: &[u64]) -> Option<&'a str> {
    authored_molecule_name(doc, atoms).or_else(|| {
        crate::linked_properties::caption(doc, atoms)
            .filter(|link| !link.needs_name())
            .and_then(|link| nonempty(&link.name))
    })
}

pub fn drawn_name<'a>(doc: &'a Document, atoms: &[u64]) -> Option<&'a str> {
    compound_label(doc, atoms).or_else(|| molecule_name(doc, atoms))
}

fn nonempty(value: &str) -> Option<&str> {
    (!value.trim().is_empty()).then_some(value)
}

pub fn calculation(doc: &Document, atoms: &[u64]) -> Document {
    let source = crate::editing::selection(doc, atoms);
    Document {
        atoms: source.atoms,
        bonds: source.bonds,
        models: source.models,
        generic: source.generic,
        abbreviations: source.abbreviations,
        version: source.version,
        ..Document::default()
    }
}
