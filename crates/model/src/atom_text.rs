//! Text at an atom endpoint: an element, a real collapsed group, or a named dummy.
use crate::{
    document::Document,
    editing::ELEMENTS,
    typography::{Script, ScriptRun},
};
/// Largest formal charge magnitude entered by the atom charge shortcut.
pub const MAX_ENTERED_CHARGE: i32 = 15;

/// Report the retained formal charge after replacing a crystal site's element.
pub fn charge_kept_status(element: &str, charge: i32) -> String {
    let amount = charge.unsigned_abs();
    format!(
        "{element}{}{}: charge kept · Edit atom label to change it",
        if amount > 1 {
            amount.to_string()
        } else {
            String::new()
        },
        if charge > 0 { "+" } else { "−" }
    )
}

fn known_group(text: &str) -> bool {
    crate::abbreviations::is_group_label(text)
}
/// Reverse spellings with another reading. Read from the bond, NC is an
/// isocyanide and OCN a cyanate; neither is a catalog group.
const SIDED: [&str; 2] = ["NC", "OCN"];
/// Explains why [`wrong_side`] text stays a text label.
pub const WRONG_SIDE: &str = "Text on a dummy atom. Read from this bond, NC is an isocyanide and OCN a cyanate, which have no catalog group. Type CN or NCO for the nitrile or isocyanate.";
/// Whether `text` is NC or OCN typed where the bond does not meet its last
/// letter: only on a left-hand end do they read as the reverse of CN and NCO.
pub fn wrong_side(doc: &Document, id: u64, text: &str) -> bool {
    sided(text) && !left_hand_end(doc, id)
}
/// NC or OCN found as the bundled reverse spelling; a user group with that
/// spelling has no second reading.
fn sided(text: &str) -> bool {
    use crate::chemistry::abbreviations::{Spelling, lookup};
    let text = text.trim();
    SIDED.contains(&text)
        && matches!(lookup(text), Ok(Some((preset, Spelling::Reverse))) if !preset.user)
}
/// An atom whose outside bonds all leave to the right, so a label on it
/// reads toward the bond.
fn left_hand_end(doc: &Document, id: u64) -> bool {
    let Some(atom) = doc.atom(id) else {
        return false;
    };
    let members = doc
        .abbreviation(id)
        .map(|g| g.members.clone())
        .unwrap_or_default();
    let mut others = doc
        .bonds
        .iter()
        .filter_map(|b| match (b.a == id, b.b == id) {
            (true, _) => Some(b.b),
            (_, true) => Some(b.a),
            _ => None,
        })
        .filter(|other| !members.contains(other))
        .filter_map(|other| doc.atom(other))
        .peekable();
    others.peek().is_some() && others.all(|o| o.position.x > atom.position.x + 0.1)
}
/// A catalog spelling or full name, such as 2-Py, (HO)2B or
/// (ethoxycarbonyl)methyl, is never read as a link-node range.
fn catalog_text(text: &str) -> bool {
    known_group(text) || !crate::abbreviations::named(text).is_empty()
}
mod hydride;
mod stereo;
pub use hydride::entry;
pub use stereo::invalidate_ligand_edits;
mod from_text;
pub use from_text::{
    TEXT_TOO_LONG, text_atom_position, text_atom_refusal, text_first_glyph_center, text_ink_bounds,
    text_to_atom, text_to_atom_toward,
};

/// Whether text is one of the fixed condensed spellings below.
pub(crate) fn is_formula_group(text: &str) -> bool {
    formula_group(text).is_some()
}

/// Unambiguous condensed spellings of existing structural definitions.
fn formula_group(text: &str) -> Option<(&'static str, &'static str)> {
    match text {
        "C2H5" | "C₂H₅" => Some(("Et", "H5C2")),
        "CH2CH3" | "CH₂CH₃" => Some(("Et", "H3CH2C")),
        "OCH3" | "OCH₃" => Some(("OMe", "H3CO")),
        "OC2H5" | "OC₂H₅" => Some(("OEt", "H5C2O")),
        _ => None,
    }
}

fn mass_digit(c: char) -> Option<char> {
    match c {
        '0'..='9' => Some(c),
        '⁰' => Some('0'),
        '¹' => Some('1'),
        '²' => Some('2'),
        '³' => Some('3'),
        '⁴' => Some('4'),
        '⁵' => Some('5'),
        '⁶' => Some('6'),
        '⁷' => Some('7'),
        '⁸' => Some('8'),
        '⁹' => Some('9'),
        _ => None,
    }
}

/// Split a nuclide into its mass number and ordinary element/hydride spelling.
/// Isotope masses come from the same table used for molecular properties.
fn nuclide(text: &str) -> Result<Option<(u16, &str)>, String> {
    if matches!(text, "D" | "T") {
        return Ok(Some((if text == "D" { 2 } else { 3 }, "H")));
    }
    let end = text
        .char_indices()
        .find(|(_, c)| mass_digit(*c).is_none())
        .map_or(text.len(), |(index, _)| index);
    if end == 0 || end == text.len() {
        return Ok(None);
    }
    let body = text.get(end..).ok_or("Invalid nuclide symbol")?;
    let explicit = hydride::parse(body)?;
    let element = explicit.as_ref().map_or(body, |h| h.element.as_str());
    let Some(number) = crate::chemistry::ELEMENTS
        .iter()
        .position(|entry| entry.symbol == element && element != "*")
    else {
        return Ok(None);
    };
    let mass: String = text
        .chars()
        .take_while(|c| mass_digit(*c).is_some())
        .filter_map(mass_digit)
        .collect();
    let isotope = mass.parse::<u16>().ok().filter(|&isotope| {
        crate::chemistry::ISOTOPES
            .binary_search_by_key(&(number as u8, isotope), |&(n, i, _)| (n, i))
            .is_ok()
    });
    isotope.map(|isotope| Some((isotope, body))).ok_or_else(|| {
        format!("{text} is not a known nuclide. Enter a known mass number for {element}, or choose Text label.")
    })
}

pub(crate) fn is_nuclide(text: &str) -> bool {
    nuclide(text).is_ok_and(|parsed| parsed.is_some())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Auto,
    Text,
    Group,
}
impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Auto => "Automatic",
            Self::Text => "Text label (dummy atom)",
            Self::Group => "Chemical abbreviation",
        })
    }
}
/// Describes what Apply creates. Manual script runs in Automatic mode keep the
/// text out of the generic grammar, as in [`apply_with_scripts`].
pub fn description(text: &str, runs: &[ScriptRun], mode: Mode) -> &'static str {
    let generic = (mode == Mode::Group || mode == Mode::Auto && runs.is_empty())
        && !catalog_text(text.trim());
    let isotope = mode != Mode::Text
        && if mode == Mode::Auto && !runs.is_empty() {
            trimmed_label_scripts(text, runs)
                .and_then(|(text, runs)| manual_chemical_entry(text, &runs))
                .is_ok_and(|chemical| chemical.is_some_and(|text| is_nuclide(&text)))
        } else {
            is_nuclide(text.trim())
        };
    if generic && text.contains(',') {
        "A finite list of element or chemical group alternatives. Expand generic structures generates each combination."
    } else if mode == Mode::Text {
        "Text on a dummy atom; existing bonds stay connected."
    } else if isotope {
        "An atom of the entered isotope. Type the element alone to restore its natural isotope composition."
    } else if generic && repeat_label(text.trim()) {
        "A repeat of one atom over the typed count range. Expand generic structures generates each count."
    } else if crate::ligands::LABELS.contains(&text.trim()) {
        "A real Cp (C5H5−) or Cp* (C10H15−) ligand with a five-center attachment. Metal charge stays as entered."
    } else if mode == Mode::Group || group_label(text.trim()) {
        "A real chemical group. Expand in Labels & chemistry → Chemical abbreviations. Requires a single-bond endpoint."
    } else if let Ok(Some(explicit)) = hydride::parse(text.trim()) {
        if explicit.charged_element {
            "An element with the typed charge. Hydrogens are not added; type the element alone to restore automatic hydrogens."
        } else {
            "An atom with the entered hydrogen count. Checking chemistry will not rewrite this label. Type the element alone to restore automatic hydrogens."
        }
    } else if ELEMENTS.contains(&text.trim()) || text.trim() == "*" {
        "An element symbol (or * for a dummy atom)."
    } else {
        "Text on a dummy atom; existing bonds stay connected."
    }
}

/// Suggests the labels of the catalog groups that the text names, such as
/// "Did you mean Morph?" for morpholino. Names never type as groups.
pub fn suggestions(text: &str, mode: Mode) -> Vec<String> {
    if mode == Mode::Text || known_group(text.trim()) || is_nuclide(text.trim()) {
        return vec![];
    }
    crate::abbreviations::named(text)
}

/// A readable hint for the separately selectable catalog labels.
pub fn suggestion(text: &str, mode: Mode) -> Option<String> {
    let labels = suggestions(text, mode);
    let (last, rest) = labels.split_last()?;
    Some(if rest.is_empty() {
        format!("Did you mean {last}?")
    } else {
        format!("Did you mean {} or {last}?", rest.join(", "))
    })
}

/// Automatic entry turns these labels into a chemical group, not one atom.
fn group_label(text: &str) -> bool {
    formula_group(text).is_some()
        || known_group(text) && !ELEMENTS.contains(&text) && !chemical_only_alias(text)
}

/// IUPAC peptide aliases with other meanings need an explicit chemical choice.
fn chemical_only_alias(text: &str) -> bool {
    matches!(text, "Z" | "Tos")
}

/// The finite link-node spelling that Apply turns into a repeat of one atom
/// (`[CH2]1-3`). Apply rejects groups, ligands and invalid atom labels there.
fn repeat_label(text: &str) -> bool {
    let Ok(Some((label, range))) = crate::generic::split_link_label(text) else {
        return false;
    };
    let label = label.trim();
    matches!(
        crate::generic::RepeatCount::parse(range),
        Ok(crate::generic::RepeatCount::Finite { .. })
    ) && (1..=32).contains(&label.chars().count())
        && !group_label(label)
        && !crate::ligands::LABELS.contains(&label)
        && nuclide(label).is_ok()
        && (ELEMENTS.contains(&label)
            || label == "*"
            || is_nuclide(label)
            || hydride::parse(label).is_ok())
}

/// Text in the charged element or hydride grammar (Pd2+, NH4-2) is one
/// charged atom, so generic labels never read its digits as a link range.
pub(crate) fn charged_label(text: &str) -> bool {
    let text = text.trim();
    let body = nuclide(text).ok().flatten().map_or(text, |(_, body)| body);
    hydride::parse(body).is_ok_and(|parsed| parsed.is_some_and(|h| h.charge != 0))
}

/// Returns a complete candidate; failures never partially modify the drawing.
pub fn apply(doc: &Document, id: u64, text: &str, mode: Mode) -> Result<Document, String> {
    apply_entry(doc, id, text, mode, true)
}

fn apply_entry(
    doc: &Document,
    id: u64,
    text: &str,
    mode: Mode,
    allow_generic: bool,
) -> Result<Document, String> {
    if text.chars().any(char::is_control) {
        return Err("Use a single line of printable text".into());
    }
    let text = text.trim();
    if doc.atom(id).is_some_and(|atom| atom.smarts.is_some()) {
        let mut result = doc.clone();
        result.atom_mut(id).ok_or("Missing query atom")?.smarts = Some(text.to_owned());
        result.validate()?;
        return Ok(result);
    }
    if allow_generic
        && mode != Mode::Text
        && !catalog_text(text)
        && let Some(candidate) = crate::generic::apply_label(doc, id, text)?
    {
        return Ok(candidate);
    }
    if text.is_empty() || text.chars().count() > 32 {
        return Err("Enter 1–32 characters for the atom label".into());
    }
    let atom = doc.atom(id).ok_or("The atom is no longer available")?;
    if mode != Mode::Text && crate::ligands::LABELS.contains(&text) {
        return crate::ligands::replace(doc, id, text);
    }
    if !atom.centroid.is_empty() {
        return Err(
            "This is a tracked attachment point. Edit the atom bonded to it instead.".into(),
        );
    }
    let nuclide = if mode != Mode::Text {
        nuclide(text)?
    } else {
        None
    };
    let body = nuclide.map_or(text, |(_, body)| body);
    let element = ELEMENTS.contains(&body) || body == "*";
    let sided = mode != Mode::Text && wrong_side(doc, id, text);
    if sided && mode == Mode::Group {
        return Err("Read from this bond, NC is an isocyanide and OCN a cyanate, which have no catalog group. Type CN or NCO, or choose Text label.".into());
    }
    let formula = (mode != Mode::Text).then(|| formula_group(text)).flatten();
    let explicit = if mode != Mode::Text && !element {
        hydride::parse(body)
    } else {
        Ok(None)
    };
    let replaced_group = doc.abbreviation(id).filter(|_| {
        mode != Mode::Text
            && (mode == Mode::Auto && element || !known_group(text))
            && formula.is_none()
            && (element || explicit.as_ref().is_ok_and(|h| h.is_some()))
    });
    if mode == Mode::Group
        && replaced_group.is_none()
        && !known_group(text)
        && formula.is_none()
        && let Some(group) = doc.abbreviation(id)
    {
        let mut result = doc.clone();
        let renamed = result
            .abbreviations
            .iter_mut()
            .find(|g| g.anchor == id)
            .ok_or("Missing group")?;
        if group.label != text {
            renamed.label = text.into();
            renamed.reverse_label.clear();
        }
        result.validate()?;
        return Ok(result);
    }
    if replaced_group.is_none()
        && (mode == Mode::Group && nuclide.is_none()
            || formula.is_some()
            || mode == Mode::Auto && !sided && group_label(text))
    {
        let selected = doc
            .abbreviation(id)
            .map(|a| a.members.clone())
            .unwrap_or_else(|| vec![id]);
        if doc.abbreviation(id).is_some_and(|a| a.label == text) {
            return Ok(doc.clone());
        }
        if doc.generic.repeats.iter().any(|u| u.members.contains(&id)) {
            return Err(
                "Clear the repeating unit before replacing a member with a chemical group".into(),
            );
        }
        let mut clean = doc.clone();
        clean.generic.alternatives.retain(|s| s.atom != id);
        clean.generic.links.retain(|s| s.atom != id);
        if let Some(atom) = clean.atom_mut(id) {
            atom.display.set_variable(None);
        }
        let mut result = match formula {
            Some((label, _)) => crate::chemistry::abbreviations::replace_bundled_with_policy(
                &clean,
                &selected,
                label,
                crate::chemistry::abbreviations::AttachmentPolicy::SharedAnchor,
            ),
            None => crate::chemistry::abbreviations::replace_with_policy(
                &clean,
                &selected,
                text,
                crate::chemistry::abbreviations::AttachmentPolicy::SharedAnchor,
            ),
        }
        .map_err(|e| format!("{e}. Choose Text label to use the text without a chemical group."))?;
        // The template is planar; retain the original anchor's position and depth.
        let anchor = result
            .atom(id)
            .ok_or("The abbreviation has no attachment atom")?;
        let shift = crate::document::Point::new(
            atom.position.x - anchor.position.x,
            atom.position.y - anchor.position.y,
        );
        let members = result
            .abbreviation(id)
            .ok_or("The abbreviation is unavailable")?
            .members
            .clone();
        for a in result.atoms.iter_mut().filter(|a| members.contains(&a.id)) {
            a.position = a.position.offset(shift.x, shift.y);
            a.depth = atom.depth;
        }
        if let Some((_, reverse)) = formula
            && let Some(group) = result.abbreviations.iter_mut().find(|g| g.anchor == id)
        {
            group.label = text.into();
            group.reverse_label = reverse.into();
        }
        // The new group reads from the side the replaced label did: a group
        // keeps its alignment, and a left-facing HO makes OBn read BnO. A
        // group without a reverse spelling (ONp) cannot turn, so it never
        // takes Right, which forces the reversed reading; Above, Center and
        // Left still carry over.
        let reversible = result
            .abbreviation(id)
            .is_some_and(|g| !g.reverse_label.is_empty());
        let alignment = match doc.abbreviation(id) {
            Some(old) => (reversible
                || old.alignment != crate::abbreviations::LabelAlignment::Right)
                .then_some(old.alignment),
            None if !reversible => None,
            None => (crate::atom_labels::appendage_position(atom, doc, None)
                == crate::atom_labels::HydrogenPosition::Left
                && result
                    .abbreviation(id)
                    .is_some_and(|g| !g.faces_left(&result)))
            .then_some(crate::abbreviations::LabelAlignment::Right),
        };
        if let Some(alignment) = alignment
            && let Some(group) = result.abbreviations.iter_mut().find(|g| g.anchor == id)
        {
            group.alignment = alignment;
        }
        if doc
            .abbreviation(id)
            .is_none_or(|group| group.alignment.is_auto())
            && let Some(alignment) = crate::scene::clearer_orientation(&result, id)
            && let Some(group) = result
                .abbreviations
                .iter_mut()
                .find(|group| group.anchor == id)
        {
            group.alignment = alignment;
        }
        invalidate_ligand_edits(doc, &mut result, &selected)?;
        result.validate()?;
        return Ok(result);
    }
    if replaced_group.is_none() && doc.abbreviations.iter().any(|a| a.members.contains(&id)) {
        return Err(
            "Expand this abbreviation before replacing an individual atom with text or an element."
                .into(),
        );
    }
    let mut stripped;
    let doc = if let Some(group) = replaced_group {
        stripped = doc.clone();
        let removed: Vec<_> = group.members.iter().copied().filter(|&a| a != id).collect();
        stripped.expand_abbreviations(&[id]);
        stripped.delete(&removed);
        &stripped
    } else {
        doc
    };
    let explicit = explicit?;
    let new_element = if let Some(h) = &explicit {
        h.element.as_str()
    } else if mode != Mode::Text && element {
        body
    } else {
        "*"
    };
    let variable =
        (new_element == "*" && (text != "*" || mode == Mode::Text)).then(|| text.to_owned());
    let crystal = doc
        .models
        .iter()
        .any(|m| m.cell.is_some() && m.contains(id));
    let mut result = doc.clone();
    result.generic.alternatives.retain(|s| s.atom != id);
    result.generic.links.retain(|s| s.atom != id);
    let a = result
        .atom_mut(id)
        .ok_or("The atom is no longer available")?;
    let previous = (
        a.element.clone(),
        a.isotope,
        a.charge,
        a.explicit_h,
        a.no_implicit,
    );
    if a.element != new_element {
        a.element = new_element.into();
        a.charge = 0;
        a.isotope = 0;
        a.explicit_h = 0;
        a.label_h = 0;
        a.no_implicit = new_element == "*";
        a.radical_electrons = 0;
        a.singlet = false;
        // Leave the winding for invalidate_ligand_edits to clear along
        // with any projection marks owned by this atom.
    }
    a.display.set_variable(variable);
    if let Some((isotope, _)) = nuclide {
        a.isotope = u32::from(isotope);
    } else if mode != Mode::Text && (element || explicit.is_some()) {
        a.isotope = 0;
    }
    if let Some(h) = &explicit {
        a.explicit_h = h.hydrogens;
        a.no_implicit = true;
        a.label_h = h.hydrogens;
        a.charge = h.charge;
        // An entered charge is shown, even where a shortcut hid one.
        a.display.hide_charge = false;
    } else if mode != Mode::Text && element && new_element != "*" {
        a.explicit_h = 0;
        a.no_implicit = nuclide.is_some() && new_element == "H";
    }
    if new_element == "*" {
        a.no_implicit = true;
        a.explicit_h = 0;
        a.label_h = 0;
    }
    // Crystal sites remain explicit when their element or charge is edited.
    // The import never inferred missing hydrogens, and a substitution must not
    // silently change that policy.
    if crystal {
        a.no_implicit = true;
        if explicit.is_none() && mode != Mode::Text && element && new_element != "*" {
            a.charge = 0;
        }
    }
    if new_element == "C" {
        a.display.carbons = Some(crate::atom_labels::Carbons::All);
    }
    if replaced_group.is_some()
        || previous
            != (
                a.element.clone(),
                a.isotope,
                a.charge,
                a.explicit_h,
                a.no_implicit,
            )
    {
        let affected = replaced_group.map_or(std::slice::from_ref(&id), |g| g.members.as_slice());
        invalidate_ligand_edits(doc, &mut result, affected)?;
    }
    result.validate()?;
    Ok(result)
}

/// Apply manually formatted input as one complete candidate. With no manual
/// runs, entry retains the ordinary element, group and generic-label grammar.
pub fn apply_with_scripts(
    doc: &Document,
    id: u64,
    text: &str,
    runs: &[ScriptRun],
    mode: Mode,
) -> Result<Document, String> {
    if mode == Mode::Group || runs.is_empty() {
        return apply(doc, id, text, mode);
    }
    if text.chars().any(char::is_control) {
        return Err("Use a single line of printable text".into());
    }
    let (text, runs) = trimmed_label_scripts(text, runs)?;
    if runs.is_empty() {
        return apply(doc, id, text, mode);
    }
    if mode == Mode::Auto
        && let Some(chemical) = manual_chemical_entry(text, &runs)?
    {
        return apply_entry(doc, id, &chemical, Mode::Auto, false);
    }
    let mut result = apply(doc, id, text, Mode::Text)?;
    let atom = result
        .atom_mut(id)
        .ok_or("The atom is no longer available")?;
    atom.display.set_variable(Some(text.to_owned()));
    atom.display.label_scripts = runs;
    result.validate()?;
    Ok(result)
}

/// Trim as plain entry does, moving manual script ranges with the text.
fn trimmed_label_scripts<'a>(
    text: &'a str,
    runs: &[ScriptRun],
) -> Result<(&'a str, Vec<ScriptRun>), String> {
    let lead = text.len() - text.trim_start().len();
    let text = text.trim();
    let runs: Vec<_> = runs
        .iter()
        .map(|run| ScriptRun {
            start: run.start.clamp(lead, lead + text.len()) - lead,
            end: run.end.clamp(lead, lead + text.len()) - lead,
            script: run.script,
        })
        .collect();
    Ok((
        text,
        crate::typography::normalize_label_scripts(text, &runs)?,
    ))
}

/// The chemical spelling of manually scripted input, when atom entry accepts it.
/// Caption previews use this same classification without applying an edit.
fn manual_chemical_entry(text: &str, runs: &[ScriptRun]) -> Result<Option<String>, String> {
    if let Some(chemical) = manual_chemical_text(text, runs) {
        // Lowered leading digits are text, not a mass number.
        let mass_end = text
            .char_indices()
            .find(|(_, c)| mass_digit(*c).is_none())
            .map_or(text.len(), |(index, _)| index);
        if mass_end > 0
            && runs
                .iter()
                .any(|run| run.script == Script::Subscript && run.start < mass_end)
        {
            return Ok(None);
        }
        let isotope = nuclide(&chemical)?;
        let body = isotope.map_or(chemical.as_str(), |(_, body)| body);
        let element = ELEMENTS.contains(&body) || body == "*";
        let digit = |c: char| {
            c.is_ascii_digit()
                || ('₀'..='₉').contains(&c)
                || matches!(c, '⁰' | '¹' | '²' | '³' | '⁴' | '⁵' | '⁶' | '⁷' | '⁸' | '⁹')
        };
        let lowered = |run: &ScriptRun| {
            text.get(run.start..run.end)
                .filter(|_| run.script == Script::Subscript)
        };
        // Lowered counts in a known group (CO2Me) are its ordinary formula
        // look, so the label stays the real group rather than dummy text.
        if !element
            && !chemical_only_alias(&chemical)
            && (known_group(&chemical) || formula_group(&chemical).is_some())
            && runs
                .iter()
                .all(|run| lowered(run).is_some_and(|s| s.chars().all(digit)))
        {
            return Ok(Some(chemical));
        }
        // A manually lowered digit is a count, never an element charge.
        let lowered_count = runs
            .iter()
            .any(|run| lowered(run).is_some_and(|s| s.chars().any(digit)));
        let lowered_element_count = lowered_count
            && body
                .find(|c: char| !c.is_ascii_alphabetic())
                .and_then(|end| body.get(..end))
                .is_some_and(|symbol| symbol != "H" && ELEMENTS.contains(&symbol));
        let explicit = if element || lowered_element_count {
            None
        } else {
            hydride::parse(body)?
        };
        if element || explicit.is_some() {
            return Ok(Some(chemical));
        }
    }
    Ok(None)
}

/// A trailing manual superscript distinguishes a charge from an H count:
/// NH with lowered 4 and raised 2+ enters the unambiguous grammar NH4+2.
fn manual_chemical_text(text: &str, runs: &[ScriptRun]) -> Option<String> {
    if let Some(mass) = runs.first().filter(|run| {
        run.start == 0
            && run.end < text.len()
            && run.script == Script::Superscript
            && text
                .get(..run.end)
                .is_some_and(|s| s.chars().all(|c| mass_digit(c).is_some()))
    }) {
        let prefix: String = text
            .get(..mass.end)?
            .chars()
            .filter_map(mass_digit)
            .collect();
        let body = text.get(mass.end..)?;
        let shifted: Vec<_> = runs
            .iter()
            .skip(1)
            .map(|run| ScriptRun {
                start: run.start - mass.end,
                end: run.end - mass.end,
                script: run.script,
            })
            .collect();
        return Some(prefix + &manual_chemical_text(body, &shifted)?);
    }
    let Some(charge) = runs
        .last()
        .filter(|run| run.script == Script::Superscript && run.end == text.len())
    else {
        return (!runs.iter().any(|run| run.script == Script::Superscript))
            .then(|| text.trim().to_owned());
    };
    if runs
        .iter()
        .any(|run| run.script == Script::Superscript && run.start != charge.start)
    {
        return None;
    }
    let suffix: String = text
        .get(charge.start..charge.end)?
        .trim()
        .chars()
        .map(|c| match c {
            '₀' | '⁰' => '0',
            '₁' | '¹' => '1',
            '₂' | '²' => '2',
            '₃' | '³' => '3',
            '₄' | '⁴' => '4',
            '₅' | '⁵' => '5',
            '₆' | '⁶' => '6',
            '₇' | '⁷' => '7',
            '₈' | '⁸' => '8',
            '₉' | '⁹' => '9',
            '⁺' => '+',
            '⁻' | '−' => '-',
            other => other,
        })
        .collect();
    let (sign, count) = if let Some(count) = suffix.strip_prefix('+') {
        ('+', count)
    } else if let Some(count) = suffix.strip_prefix('-') {
        ('-', count)
    } else if let Some(count) = suffix.strip_suffix('+') {
        ('+', count)
    } else {
        ('-', suffix.strip_suffix('-')?)
    };
    if !count.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let body = text.get(..charge.start)?.trim_end();
    let count = if count.is_empty() { "1" } else { count };
    Some(format!("{body}{sign}{count}"))
}

#[cfg(test)]
pub(crate) mod tests;
