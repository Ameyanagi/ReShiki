//! Drawn species labels, composition and isolated calculation inputs.
use crate::document::Document;
pub use crate::reactions::review::{
    Counts, Species, counts, formula, prepared_counts, species_formula, symbol,
};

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
