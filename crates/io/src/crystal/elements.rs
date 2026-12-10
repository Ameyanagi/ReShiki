//! Element symbols as crystal files write them.
use reshiki_model::editing::ELEMENTS;
pub(super) use reshiki_model::editing::covalent_radius;

fn known(symbol: &str) -> Option<String> {
    match symbol {
        // Deuterium and tritium are hydrogen.
        "D" | "T" => Some("H".into()),
        s => ELEMENTS.contains(&s).then(|| s.to_owned()),
    }
}

fn capitalized(letters: &str) -> String {
    let mut chars = letters.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_ascii_uppercase().to_string() + &chars.as_str().to_ascii_lowercase()
    })
}

/// The leading letters of `text`, at most two.
fn letters(text: &str) -> &str {
    let end = text
        .char_indices()
        .take_while(|(i, c)| *i < 2 && c.is_ascii_alphabetic())
        .map(|(i, c)| i + c.len_utf8())
        .last()
        .unwrap_or(0);
    text.get(..end).unwrap_or_default()
}

/// An element and charge from a symbol column such as `Na`, `O2-`, `Fe3+`,
/// `Cl1-` or `S`, in any case; the charge is 0 without a sign.
pub(super) fn from_symbol(text: &str) -> Option<(String, i32)> {
    let text = text.trim();
    let head = letters(text);
    let element = known(&capitalized(head)).or_else(|| known(&capitalized(head.get(..1)?)))?;
    let rest = text
        .get(element_length(text, &element)..)
        .unwrap_or_default();
    Some((element, charge(rest)))
}

/// How many characters of `text` spell `element` (D and T spell hydrogen).
fn element_length(text: &str, element: &str) -> usize {
    if element == "H" && !text.to_ascii_uppercase().starts_with('H') {
        1
    } else {
        element.len()
    }
}

/// The charge in what follows a symbol: `2-`, `+3`, `+` or nothing.
fn charge(rest: &str) -> i32 {
    let rest = rest.trim();
    let sign = if rest.contains('-') {
        -1
    } else if rest.contains('+') {
        1
    } else {
        return 0;
    };
    let digits: String = rest.chars().filter(char::is_ascii_digit).collect();
    sign * digits.parse::<i32>().unwrap_or(1).min(9)
}

/// An element from an atom label such as `C1`, `Cl2A` or `O1W`: a second
/// lowercase letter makes a two-letter symbol when there is one, else the
/// first letter alone, else both letters.
pub(super) fn from_label(text: &str) -> Option<String> {
    let head = letters(text.trim());
    let one = head.get(..1).and_then(|l| known(&capitalized(l)));
    let two = (head.len() == 2)
        .then(|| known(&capitalized(head)))
        .flatten();
    let lower = head.chars().nth(1).is_some_and(|c| c.is_ascii_lowercase());
    if lower { two.or(one) } else { one.or(two) }
}

/// The element of atomic number `z`.
pub(super) fn from_number(z: usize) -> Option<String> {
    ELEMENTS.get(z.checked_sub(1)?).map(|s| (*s).to_owned())
}

/// Whether an element is a metal: not a nonmetal, metalloid or noble gas.
pub(super) fn metal(symbol: &str) -> bool {
    !matches!(
        symbol,
        "H" | "He"
            | "B"
            | "C"
            | "N"
            | "O"
            | "F"
            | "Ne"
            | "Si"
            | "P"
            | "S"
            | "Cl"
            | "Ar"
            | "Ge"
            | "As"
            | "Se"
            | "Br"
            | "Kr"
            | "Sb"
            | "Te"
            | "I"
            | "Xe"
            | "At"
            | "Rn"
    )
}

/// Whether an element forms the anions of salts, oxides and carbides.
pub(super) fn anion(symbol: &str) -> bool {
    matches!(
        symbol,
        "C" | "N" | "O" | "F" | "P" | "S" | "Cl" | "Se" | "Br" | "Te" | "I"
    )
}
