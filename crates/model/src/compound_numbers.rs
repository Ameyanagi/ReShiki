//! Compound labels are ordinary bold annotations attached to atom instances.
//! A structured reference keeps the compound label separate from this
//! occurrence's punctuation and yield. Ordinary text edits pin the visible text.
use crate::{
    document::{Annotation, Document, Point},
    typography::{Script, TextAlign, TextFormat},
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

mod identity;
mod series;
pub use identity::{IDENTITY_PREFIX, identity};
pub use series::{CompoundSeries, SeriesChanges, SeriesScope};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompoundNumber {
    pub annotation: u64,
    pub atoms: Vec<u64>,
    /// Last written text, to recognize ordinary text editing.
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fixed: bool,
    /// Absent on ordinary sequential numbers and hand-edited annotations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<CompoundReference>,
}

/// One occurrence of a shared compound label. The structure is read from
/// the linked atoms when applying labels, never cached in the annotation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompoundReference {
    pub label: String,
    pub parentheses: bool,
    pub yield_text: String,
    pub automatic: bool,
    /// This occurrence can reserve its number without identifying a compound.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
}

impl CompoundReference {
    /// Recognize only the numeric captions we render, e.g. "(3a), 82%".
    /// Never guess where the compound name ends in arbitrary prose.
    fn formatted(text: &str) -> Option<Self> {
        let (wrapped, yield_text) = match text.split_once(", ") {
            Some((n, y)) => {
                let percent = y.strip_suffix('%')?.parse::<f64>().ok()?;
                if !percent.is_finite() {
                    return None;
                }
                (n, y)
            }
            None => (text, ""),
        };
        let inner = wrapped.strip_prefix('(').and_then(|n| n.strip_suffix(')'));
        let label = inner.unwrap_or(wrapped);
        if (inner.is_none() && yield_text.is_empty())
            || family(label).is_none()
            || !label.chars().all(|c| c.is_ascii_alphanumeric())
        {
            return None;
        }
        Some(Self {
            label: label.to_owned(),
            parentheses: inner.is_some(),
            yield_text: yield_text.to_owned(),
            automatic: false,
            local: false,
        })
    }

    /// The exact text displayed on the page, including any yield suffix.
    pub fn text(&self) -> String {
        let mut text = if self.parentheses {
            format!("({})", self.label)
        } else {
            self.label.clone()
        };
        if !self.yield_text.is_empty() {
            text.push_str(", ");
            text.push_str(&self.yield_text);
        }
        text
    }

    fn checked_text(&self) -> Result<String, String> {
        if self.local && self.automatic {
            return Err("A label for this occurrence needs a fixed value.".into());
        }
        if self.label.trim().is_empty()
            || self
                .label
                .chars()
                .chain(self.yield_text.chars())
                .any(char::is_control)
        {
            return Err("Enter a compound label and keep the label and yield on one line.".into());
        }
        let text = self.text();
        Annotation::validate_text(&text)?;
        Ok(text)
    }
}

impl CompoundNumber {
    pub(crate) fn reference_bytes(&self) -> usize {
        self.reference
            .as_ref()
            .map_or(0, |r| r.label.len() + r.yield_text.len())
    }

    pub fn label_text(&self) -> &str {
        self.reference.as_ref().map_or(&self.text, |r| &r.label)
    }

    // A direct text edit can still be waiting for pin_edits. Compare the
    // underlying number in both the old caption form and structured labels.
    fn reservation<'a>(&'a self, displayed: &'a str) -> Result<std::borrow::Cow<'a, str>, String> {
        if displayed == self.text && self.reference.is_some() {
            return Ok(self.label_text().into());
        }
        if let Some(r) = CompoundReference::formatted(displayed) {
            return Ok(r.label.into());
        }
        if displayed.contains('%') || displayed.starts_with('(') {
            return Err(format!(
                "Open Compound labels for “{displayed}” and separate the label, parentheses and yield before sharing it."
            ));
        }
        Ok(displayed.into())
    }

    /// Shared automatic labels are fixed for ordinary sequential renumbering.
    pub fn is_automatic(&self) -> bool {
        self.reference.as_ref().map_or(!self.fixed, |r| r.automatic)
    }

    fn matches(&self, atoms: &[u64]) -> bool {
        self.atoms.len() == atoms.len() && self.atoms.iter().all(|id| atoms.contains(id))
    }

    fn replace_text(&mut self, caption: &mut Annotation, text: String) {
        if caption.text != text {
            let centre = caption.centre();
            // The editor preserves styles on the common prefix and suffix.
            caption
                .format
                .edited(&caption.text, &text, 0..caption.text.len());
            caption.text.clone_from(&text);
            let (w, h) = caption.size();
            caption.position = centre.offset(-w / 2., -h / 2.);
        }
        self.text = text;
    }
}

pub fn label<'a>(doc: &'a Document, atoms: &[u64]) -> Option<&'a CompoundNumber> {
    doc.compound_numbers.iter().find(|n| n.matches(atoms))
}

/// Below the molecule and its linked chemical name/property caption. Manual
/// offsets remain offsets from this anchor, including when another caption grows.
fn anchor(doc: &Document, atoms: &[u64]) -> Option<Point> {
    let (lo, hi) = crate::scene::selection_bounds(doc, atoms)?;
    let mut bottom = hi.y;
    let captions = doc
        .molecule_names
        .iter()
        .map(|n| (n.annotation, &n.atoms))
        .chain(
            doc.property_captions
                .iter()
                .filter_map(|n| Some((n.annotation?, &n.atoms))),
        );
    for (id, members) in captions {
        if members.iter().any(|id| atoms.contains(id))
            && let Some((a, b)) = crate::scene::selection_bounds(doc, &[id])
            && a.x <= hi.x
            && b.x >= lo.x
        {
            bottom = bottom.max(b.y);
        }
    }
    Some(Point::new((lo.x + hi.x) / 2., bottom))
}

/// Add a number to one whole connected component. Existing numbers are not
/// duplicated; adding a new number also puts automatic numbers in reading order.
pub fn number(doc: &mut Document, atoms: &[u64], format: TextFormat) -> Result<(), String> {
    place(doc, atoms, format, None)
}

/// Create or replace just this occurrence. Supply the complete reference,
/// including its local punctuation and yield. Existing typography wins.
pub fn set_reference(
    doc: &mut Document,
    atoms: &[u64],
    format: TextFormat,
    reference: CompoundReference,
) -> Result<(), String> {
    // Occurrence-only labels reserve their number even when there is no
    // usable graph identity. Only compare structures if a number collides.
    if reference.local {
        for link in &doc.compound_numbers {
            if link.matches(atoms) || identity::illustration(doc, &link.atoms) {
                continue;
            }
            let caption = doc
                .annotations
                .iter()
                .find(|a| a.id == link.annotation)
                .ok_or("A compound label has lost its annotation.")?;
            let wanted = reference.label.trim();
            let label = match link.reservation(&caption.text) {
                Ok(label) => label,
                Err(error) => {
                    // A local edit need not interpret arbitrary prose. Only
                    // ask to disambiguate this particular label if it appears
                    // verbatim or in parentheses in the other caption.
                    let displayed = caption.text.trim();
                    if displayed == wanted || displayed.contains(&format!("({wanted})")) {
                        return Err(error);
                    }
                    continue;
                }
            };
            if label.trim() == wanted {
                match (identity(doc, atoms), identity(doc, &link.atoms)) {
                    (Ok(a), Ok(b)) if a == b => (),
                    _ => {
                        return Err(format!(
                            "Label “{label}” is already used. Choose a different label for this occurrence."
                        ));
                    }
                }
            }
        }
    }
    place(doc, atoms, format, Some(reference))
}

fn place(
    doc: &mut Document,
    atoms: &[u64],
    mut format: TextFormat,
    reference: Option<CompoundReference>,
) -> Result<(), String> {
    let whole = atoms
        .first()
        .map_or(vec![], |id| crate::molecule_names::component(doc, *id));
    let ids: HashSet<_> = atoms.iter().copied().collect();
    if whole.is_empty() || whole.len() != atoms.len() || !whole.iter().all(|id| ids.contains(id)) {
        return Err("Select one whole molecule to number it".into());
    }
    let text = match &reference {
        Some(r) => r.checked_text()?,
        None => "1".into(),
    };
    if let Some(link) = doc.compound_numbers.iter_mut().find(|n| n.matches(&whole)) {
        if reference.is_some() {
            let caption = doc
                .annotations
                .iter_mut()
                .find(|a| a.id == link.annotation)
                .ok_or("Missing compound label.")?;
            link.replace_text(caption, text);
            link.fixed = true;
            link.reference = reference;
        }
        return Ok(());
    }
    crate::graphics::table::require_same_cell(doc, &whole)?;
    let at = anchor(doc, &whole).ok_or("The molecule has no bounds")?;
    format.spans.clear();
    format.style.bold = true;
    format.style.formula = false;
    format.style.script = Script::Normal;
    format.style.size_pt = format.style.size_pt.max(doc.drawing_style.font_size_pt);
    format.alignment = TextAlign::Center;
    format.width_pt = None;
    format.name_breaks = false;
    let mut caption = Annotation {
        angle: 0.,
        id: doc.next_id(),
        position: at.offset(0., doc.drawing_style.font_size().max(12.) * 0.5),
        text,
        format,
    };
    caption.position.x -= caption.size().0 / 2.;
    let before = doc
        .graphics
        .iter()
        .any(|g| g.table.is_some())
        .then(|| doc.clone());
    let annotation = caption.id;
    let sequential = reference.is_none();
    doc.compound_numbers.push(CompoundNumber {
        annotation: caption.id,
        atoms: whole,
        text: caption.text.clone(),
        fixed: !sequential,
        reference,
    });
    doc.annotations.push(caption);
    if let Some(before) = before
        && let Err(error) =
            crate::graphics::table::inherit_attachment(&before, doc, &[annotation], atoms)
    {
        *doc = before;
        return Err(error);
    }
    if sequential {
        renumber(doc);
    }
    Ok(())
}

/// Commit user-written text verbatim, including in a saved inline draft.
/// Keep known numeric formatting separate from the shared part of the label.
pub fn pin_edits(doc: &mut Document) {
    for link in &mut doc.compound_numbers {
        if let Some(a) = doc.annotations.iter().find(|a| a.id == link.annotation)
            && a.text != link.text
        {
            link.fixed = true;
            let local = link.reference.as_ref().is_some_and(|r| r.local);
            link.reference = CompoundReference::formatted(&a.text);
            if local {
                link.reference
                    .get_or_insert_with(|| CompoundReference {
                        label: a.text.clone(),
                        parentheses: false,
                        yield_text: String::new(),
                        automatic: false,
                        local: true,
                    })
                    .local = true;
            }
            link.text.clone_from(&a.text);
        }
    }
}

/// A typed suffix such as 2a reserves the number family 2. Arbitrary labels
/// stay fixed too, without guessing that unrelated plain text is a number.
fn family(text: &str) -> Option<u64> {
    let digits: String = text
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse::<u64>().ok().filter(|n| *n > 0)
}

fn write(doc: &mut Document, index: usize, value: u64) {
    let Some(link) = doc.compound_numbers.get_mut(index) else {
        return;
    };
    if let Some(a) = doc.annotations.iter_mut().find(|a| a.id == link.annotation) {
        link.replace_text(a, value.to_string());
    }
}

fn next_free(used: &HashSet<u64>) -> u64 {
    let mut next = 1;
    while used.contains(&next) {
        next += 1;
    }
    next
}

/// Stable reading rows: top to bottom, then left to right. A row has a common
/// vertical band, so a tall molecule cannot chain two otherwise separate rows.
fn reading_order<'a>(doc: &Document, components: impl Iterator<Item = &'a [u64]>) -> Vec<usize> {
    let tolerance = doc.drawing_style.bond_length_world * 0.25;
    let mut items: Vec<_> = components
        .enumerate()
        .filter_map(|(i, atoms)| {
            let (lo, hi) = crate::scene::selection_bounds(doc, atoms)?;
            Some((i, lo, hi, atoms.iter().copied().min().unwrap_or(0)))
        })
        .collect();
    items.sort_by(|a, b| {
        a.1.y
            .total_cmp(&b.1.y)
            .then(a.1.x.total_cmp(&b.1.x))
            .then(a.3.cmp(&b.3))
    });
    let mut rows: Vec<(f32, f32, Vec<_>)> = vec![];
    for item in items {
        let lo = item.1.y - tolerance;
        let hi = item.2.y + tolerance;
        if let Some(row) = rows.iter_mut().find(|row| lo <= row.1 && hi >= row.0) {
            row.0 = row.0.max(lo);
            row.1 = row.1.min(hi);
            row.2.push(item);
        } else {
            rows.push((lo, hi, vec![item]));
        }
    }
    rows.into_iter()
        .flat_map(|(_, _, mut row)| {
            row.sort_by(|a, b| {
                a.1.x
                    .total_cmp(&b.1.x)
                    .then(a.1.y.total_cmp(&b.1.y))
                    .then(a.3.cmp(&b.3))
            });
            row.into_iter().map(|item| item.0)
        })
        .collect()
}

/// Renumber all managed automatic labels in one caller-owned transaction.
/// Moving molecules does not change their numbers until this is requested.
pub fn renumber(doc: &mut Document) {
    pin_edits(doc);
    let mut used: HashSet<_> = doc
        .compound_numbers
        .iter()
        .filter(|n| n.fixed)
        .filter_map(|n| family(n.label_text()))
        .collect();
    let components = doc.compound_numbers.iter().map(|n| n.atoms.as_slice());
    for index in reading_order(doc, components) {
        if doc.compound_numbers.get(index).is_some_and(|n| !n.fixed) {
            let value = next_free(&used);
            used.insert(value);
            write(doc, index, value);
        }
    }
}

/// Follow atom-only canvas previews without text edits, pinning, renumbering
/// or history work. Captions explicitly transformed with the atoms are already
/// in place. Related captions lay out first, as in the committed transaction.
pub fn preview_layout(doc: &mut Document, before: &Document) {
    if !doc.molecule_names.is_empty() {
        let moved: Vec<_> = doc
            .compound_numbers
            .iter()
            .filter(|link| {
                link.atoms.iter().any(|id| {
                    let position = |doc: &Document| doc.atom(*id).map(|a| (a.position, a.depth));
                    position(doc) != position(before)
                })
            })
            .flat_map(|link| link.atoms.iter().copied())
            .collect();
        crate::molecule_names::preview_layout(doc, &moved);
    }
    crate::linked_properties::preview_layout(doc, before);
    for link in &doc.compound_numbers {
        let Some(old) = before
            .compound_numbers
            .iter()
            .find(|n| n.annotation == link.annotation)
        else {
            continue;
        };
        let Some(caption) = doc.annotations.iter().find(|a| a.id == link.annotation) else {
            continue;
        };
        if !before
            .annotations
            .iter()
            .any(|a| a.id == caption.id && a.position == caption.position)
        {
            continue;
        }
        if let Some((from, to)) = anchor(before, &old.atoms).zip(anchor(doc, &link.atoms))
            && let Some(a) = doc.annotations.iter_mut().find(|a| a.id == link.annotation)
        {
            a.position = a.position.offset(to.x - from.x, to.y - from.y);
        }
    }
}

/// Keep existing automatic values where possible. Inserting a copied molecule
/// gives its automatic label a fresh value, while fixed copies remain fixed.
fn unique(doc: &mut Document, before: &Document) {
    // A new reference reserves its family for future copies and Renumber,
    // without changing an unrelated existing number during a label edit.
    let mut used = HashSet::new();
    let mut reserved = HashSet::new();
    for n in doc.compound_numbers.iter().filter(|n| n.fixed) {
        if let Some(value) = family(n.label_text()) {
            if n.reference.is_some() {
                reserved.insert(value);
            } else {
                used.insert(value);
            }
        }
    }
    let previous: HashSet<_> = before
        .compound_numbers
        .iter()
        .map(|n| n.annotation)
        .collect();
    let mut indices: Vec<_> = (0..doc.compound_numbers.len()).collect();
    indices.sort_by_key(|i| {
        doc.compound_numbers
            .get(*i)
            .map(|n| (!previous.contains(&n.annotation), n.annotation))
    });
    let mut pending = vec![];
    for index in indices {
        let Some(n) = doc.compound_numbers.get(index).filter(|n| !n.fixed) else {
            continue;
        };
        let existing = previous.contains(&n.annotation);
        if n.text
            .parse::<u64>()
            .ok()
            .filter(|v| *v > 0)
            .is_none_or(|v| (!existing && reserved.contains(&v)) || !used.insert(v))
        {
            pending.push(index);
        }
    }
    used.extend(reserved);
    for index in pending {
        let value = next_free(&used);
        used.insert(value);
        write(doc, index, value);
    }
}

/// Follow atom instances through moves and edits. A split follows its largest
/// surviving component (lowest atom ID breaks a tie); a join keeps a fixed
/// label in preference to an automatic one, then the lowest annotation ID.
pub fn reconcile(doc: &mut Document, before: &Document) {
    if doc.compound_numbers.is_empty() {
        return;
    }
    pin_edits(doc);
    let mut links = std::mem::take(&mut doc.compound_numbers);
    links.sort_by_key(|n| (!n.fixed, n.annotation));
    let mut claimed = HashSet::new();
    for mut link in links {
        let Some(caption) = doc.annotations.iter().find(|a| a.id == link.annotation) else {
            continue;
        };
        let mut seen = HashSet::new();
        let mut pieces = vec![];
        for id in &link.atoms {
            if seen.insert(*id) {
                let piece = crate::molecule_names::component(doc, *id);
                seen.extend(piece.iter().copied());
                if !piece.is_empty() {
                    pieces.push(piece);
                }
            }
        }
        pieces.sort_by_key(|piece| (std::cmp::Reverse(piece.len()), piece.iter().copied().min()));
        let Some(whole) = pieces
            .into_iter()
            .next()
            .filter(|p| p.iter().all(|id| !claimed.contains(id)))
        else {
            doc.delete(&[link.annotation]);
            continue;
        };
        let shift = before
            .compound_numbers
            .iter()
            .find(|old| old.annotation == link.annotation)
            .filter(|_| {
                before.annotations.iter().any(|a| {
                    a.id == caption.id
                        && (a.position == caption.position
                            || (!link.fixed || link.reference.is_some())
                                && a.text != caption.text
                                && a.centre().distance(caption.centre()) < 0.001)
                })
            })
            .and_then(|old| anchor(before, &old.atoms))
            .zip(anchor(doc, &whole));
        if let Some((from, to)) = shift
            && let Some(a) = doc.annotations.iter_mut().find(|a| a.id == link.annotation)
        {
            a.position = a.position.offset(to.x - from.x, to.y - from.y);
        }
        claimed.extend(whole.iter().copied());
        link.atoms = whole;
        doc.compound_numbers.push(link);
    }
    unique(doc, before);
}

pub fn prune(doc: &mut Document) {
    let mut removed = HashSet::new();
    let atoms: HashSet<_> = doc.atoms.iter().map(|a| a.id).collect();
    doc.compound_numbers.retain_mut(|n| {
        n.atoms.retain(|id| atoms.contains(id));
        if n.atoms.is_empty() {
            removed.insert(n.annotation);
        }
        !n.atoms.is_empty() && doc.annotations.iter().any(|a| a.id == n.annotation)
    });
    doc.annotations.retain(|a| !removed.contains(&a.id));
}

pub fn validate(doc: &Document) -> Result<(), String> {
    let mut captions = HashSet::new();
    let mut atoms = HashSet::new();
    let mut text = 0usize;
    for n in &doc.compound_numbers {
        text = text.saturating_add(n.text.len());
        if let Some(reference) = &n.reference
            && (!n.fixed || reference.checked_text()? != n.text)
        {
            return Err("Invalid compound reference.".into());
        }
        if !captions.insert(n.annotation)
            || !doc.annotations.iter().any(|a| a.id == n.annotation)
            || doc
                .molecule_names
                .iter()
                .any(|l| l.annotation == n.annotation)
            || doc
                .property_captions
                .iter()
                .any(|l| l.annotation == Some(n.annotation))
            || doc
                .arrow_labels
                .iter()
                .any(|l| l.annotation == n.annotation)
            || n.atoms.is_empty()
            || n.atoms
                .iter()
                .any(|id| !atoms.insert(*id) || doc.atom(*id).is_none())
            || n.text.len() > crate::document::MAX_ANNOTATION_TEXT
            || text > crate::document::MAX_DRAWING_TEXT
            || !n.fixed
                && n.text
                    .parse::<u64>()
                    .ok()
                    .is_none_or(|v| v == 0 || v.to_string() != n.text)
        {
            return Err("Invalid compound number link".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
