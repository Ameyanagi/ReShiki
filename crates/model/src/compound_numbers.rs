//! Compound labels are ordinary bold annotations attached to atom instances.
//! A structured reference keeps the compound label separate from this
//! occurrence's surrounding text. Ordinary text edits pin the visible text.
use crate::{
    document::{Annotation, Document, Point},
    typography::{Script, TextAlign, TextFormat},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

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
#[serde(from = "SavedReference")]
pub struct CompoundReference {
    pub label: String,
    /// Literal text on either side of the single live number. Neither
    /// participates in chemical matching or reserves another number.
    pub before: String,
    pub after: String,
    pub automatic: bool,
    /// This occurrence can reserve its number without identifying a compound.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
}

// The first label files could only wrap the number and append a yield.
#[derive(Deserialize)]
struct SavedReference {
    label: String,
    #[serde(default)]
    before: String,
    #[serde(default)]
    after: String,
    #[serde(default)]
    parentheses: bool,
    #[serde(default)]
    yield_text: String,
    automatic: bool,
    #[serde(default)]
    local: bool,
}

impl From<SavedReference> for CompoundReference {
    fn from(saved: SavedReference) -> Self {
        let SavedReference {
            label,
            mut before,
            mut after,
            parentheses,
            yield_text,
            automatic,
            local,
        } = saved;
        if parentheses {
            before.push('(');
            after.insert(0, ')');
        }
        if !yield_text.is_empty() {
            after.push_str(", ");
            after.push_str(&yield_text);
        }
        Self {
            label,
            before,
            after,
            automatic,
            local,
        }
    }
}

fn percent(text: &str) -> bool {
    text.strip_suffix('%')
        .and_then(|n| n.parse::<f64>().ok())
        .is_some_and(f64::is_finite)
}

impl CompoundReference {
    /// Recognize explicit numeric caption forms, never a number buried in prose.
    fn formatted(text: &str) -> Option<Self> {
        let label = if let Some(inner) = text.strip_prefix('(') {
            let (label, rest) = inner.split_once(')')?;
            if !rest.is_empty() && !rest.strip_prefix(", ").is_some_and(percent) {
                return None;
            }
            label
        } else if let Some((label, note)) = text.split_once(" (") {
            if !note.ends_with(')') {
                return None;
            }
            label
        } else {
            let (label, note) = text.split_once(", ")?;
            if !percent(note) {
                return None;
            }
            label
        };
        if family(label).is_none() || !label.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        let (before, after) = text.split_once(label)?;
        Some(Self {
            label: label.to_owned(),
            before: before.to_owned(),
            after: after.to_owned(),
            automatic: false,
            local: false,
        })
    }

    /// Only the middle value changes when a series is reapplied.
    pub fn text(&self) -> String {
        format!("{}{}{}", self.before, self.label, self.after)
    }

    fn checked_text(&self) -> Result<String, String> {
        if self.local && self.automatic {
            return Err("A label for this occurrence needs a fixed value.".into());
        }
        if self.label.trim().is_empty()
            || self
                .label
                .chars()
                .chain(self.before.chars())
                .chain(self.after.chars())
                .any(char::is_control)
        {
            return Err("Enter a compound label and keep the caption on one line.".into());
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
            .map_or(0, |r| r.label.len() + r.before.len() + r.after.len())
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
                "Open Compound labels for “{displayed}” and separate the label from its surrounding text before sharing it."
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

    fn replace_text(&mut self, caption: &mut Annotation, text: String, origin: Option<Point>) {
        if caption.text != text {
            let centre = caption.centre();
            // Wrap widths survive saving and reopening. At the original anchor,
            // extra lines should grow down, keeping even a custom width intact.
            let top = caption.position.y;
            let keep_top = caption.format.width_pt.is_some()
                && caption.angle == 0.
                && caption.format.alignment == TextAlign::Center
                && origin.is_some_and(|at| {
                    (centre.x - at.x).abs() < 0.001 && (top - at.y).abs() < 0.001
                });
            // The editor preserves styles on the common prefix and suffix.
            caption
                .format
                .edited(&caption.text, &text, 0..caption.text.len());
            caption.text.clone_from(&text);
            let (w, h) = caption.size();
            caption.position = centre.offset(-w / 2., -h / 2.);
            if keep_top {
                caption.position.y = top;
            }
        }
        self.text = text;
    }
}

pub fn label<'a>(doc: &'a Document, atoms: &[u64]) -> Option<&'a CompoundNumber> {
    doc.compound_numbers.iter().find(|n| n.matches(atoms))
}

#[derive(Clone, Copy)]
struct Placement {
    lo: Point,
    hi: Point,
    at: Point,
}

// Measure disjoint molecules and their linked captions in one pass. Reading
// order uses the molecule bounds. Placement also clears its names/properties.
fn placements<'a>(
    doc: &Document,
    groups: impl Iterator<Item = &'a [u64]>,
) -> Vec<Option<Placement>> {
    let mut selections: Vec<_> = groups.map(<[u64]>::to_vec).collect();
    let count = selections.len();
    if count == 0 {
        return Vec::new();
    }
    let captions = doc
        .molecule_names
        .iter()
        .map(|n| (n.annotation, &n.atoms))
        .chain(
            doc.property_captions
                .iter()
                .filter_map(|n| Some((n.annotation?, &n.atoms))),
        );
    let mut linked = Vec::new();
    let mut shared_frame = false;
    if !doc.molecule_names.is_empty() || !doc.property_captions.is_empty() || !doc.models.is_empty()
    {
        let owner: HashMap<_, _> = selections
            .iter()
            .enumerate()
            .flat_map(|(i, ids)| ids.iter().map(move |&id| (id, i)))
            .collect();
        shared_frame = count > 1
            && doc.models.iter().any(|model| {
                if model.display == crate::models3d::Display::TwoD {
                    return false;
                }
                let mut groups = model
                    .linked_ids(doc)
                    .into_iter()
                    .filter_map(|id| owner.get(&id));
                groups
                    .next()
                    .is_some_and(|first| groups.any(|group| group != first))
            });
        for (id, members) in captions {
            let targets: HashSet<_> = members
                .iter()
                .filter_map(|id| owner.get(id).copied())
                .collect();
            if !targets.is_empty() {
                selections.push(vec![id]);
                linked.push(targets);
            }
        }
    }
    let bounds = if !shared_frame {
        crate::scene::selections_bounds(doc, &selections)
    } else {
        // A single model frame can belong to more than one component.
        selections
            .iter()
            .map(|ids| crate::scene::selection_bounds(doc, ids))
            .collect()
    };
    let mut entries: Vec<_> = bounds
        .iter()
        .take(count)
        .map(|b| {
            b.map(|(lo, hi)| Placement {
                lo,
                hi,
                at: Point::new((lo.x + hi.x) / 2., hi.y),
            })
        })
        .collect();
    for (targets, extra) in linked.into_iter().zip(bounds.into_iter().skip(count)) {
        let Some((left, right)) = extra else { continue };
        for i in targets {
            if let Some(Some(p)) = entries.get_mut(i)
                && left.x <= p.hi.x
                && right.x >= p.lo.x
            {
                p.at.y = p.at.y.max(right.y);
            }
        }
    }
    entries
}

fn anchor(doc: &Document, atoms: &[u64]) -> Option<Point> {
    placements(doc, std::iter::once(atoms))
        .pop()
        .flatten()
        .map(|p| p.at)
}

/// Add a number to one whole connected component. Existing numbers are not
/// duplicated; adding a new number also puts automatic numbers in reading order.
pub fn number(doc: &mut Document, atoms: &[u64], format: TextFormat) -> Result<(), String> {
    place(doc, atoms, format, None)
}

/// Create or replace just this occurrence. Supply the complete reference,
/// including the text around the number. Existing typography wins.
pub fn set_reference(
    doc: &mut Document,
    atoms: &[u64],
    format: TextFormat,
    reference: CompoundReference,
) -> Result<(), String> {
    // Occurrence-only labels reserve their number even when there is no
    // usable graph identity. Only compare structures if a number collides.
    if reference.local {
        let mut matcher = None;
        let captions: HashMap<_, _> = doc.annotations.iter().map(|a| (a.id, a)).collect();
        for link in &doc.compound_numbers {
            if link.matches(atoms) || identity::illustration(doc, &link.atoms) {
                continue;
            }
            let caption = captions
                .get(&link.annotation)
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
                let matcher = matcher.get_or_insert_with(|| identity::Matcher::new(doc));
                match (matcher.key(atoms), matcher.key(&link.atoms)) {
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
    place(doc, atoms, format, Some(reference))?;
    fit_caption(doc, atoms);
    Ok(())
}

fn caption_origin(doc: &Document, at: Point) -> Point {
    at.offset(0., doc.drawing_style.font_size().max(12.) * 0.5)
}

// A custom caption can run into a neighbouring number on a crowded scheme.
// Only wrap the occurrence being edited, and only at its default position.
// Leave moved, resized and rotated text boxes entirely under manual control.
fn fit_caption(doc: &mut Document, atoms: &[u64]) {
    let Some(link) = label(doc, atoms) else {
        return;
    };
    let Some(caption) = doc.annotations.iter().find(|a| a.id == link.annotation) else {
        return;
    };
    if !caption.text.contains(' ')
        || caption.angle != 0.
        || caption.format.width_pt.is_some()
        || caption.format.alignment != TextAlign::Center
    {
        return;
    }
    let Some(at) = anchor(doc, atoms).map(|p| caption_origin(doc, p)) else {
        return;
    };
    let (lo, hi) = caption.bounds();
    let centre = (lo.x + hi.x) / 2.;
    if (centre - at.x).abs() > 0.001 || (lo.y - at.y).abs() > 0.001 {
        return;
    }
    let gap = doc.drawing_style.font_size() * 0.25;
    let mut room = (hi.x - lo.x) / 2.;
    for other in &doc.annotations {
        if other.id == caption.id {
            continue;
        }
        let (a, b) = other.bounds();
        if a.y < hi.y && b.y > lo.y {
            room = room.min((a.x - centre).max(centre - b.x) - gap);
        }
    }
    let width = 2. * room * crate::style::DEFAULT.points_per_world();
    if 2. * room >= hi.x - lo.x || !(10.0..=2000.0).contains(&width) {
        return;
    }
    // Keep a parenthesized note together on the second line when it fits.
    let mut wrapped = caption.clone();
    let mut target = width;
    if let Some(reference) = &link.reference
        && reference.after.starts_with(" (")
        && reference.after.ends_with(')')
        && caption.format.spans.is_empty()
    {
        let split = caption.text.len() - reference.after.len() + 1;
        let (prefix, note) = caption.text.split_at(split);
        let measure = |part: &str| crate::typography::layout(part, &caption.format).width;
        let needed = measure(prefix).max(measure(note)) * crate::style::DEFAULT.points_per_world();
        target = width.min(needed.ceil().max(10.));
    }
    wrapped.format.width_pt = Some(target);
    let (w, h) = wrapped.size();
    if w > 2. * room + 0.001 || h <= hi.y - lo.y + 0.001 {
        return;
    }
    wrapped.position.x = centre - w / 2.;
    if let Some(a) = doc.annotations.iter_mut().find(|a| a.id == wrapped.id) {
        *a = wrapped;
    }
}

fn place(
    doc: &mut Document,
    atoms: &[u64],
    format: TextFormat,
    reference: Option<CompoundReference>,
) -> Result<(), String> {
    let whole = atoms
        .first()
        .map_or(vec![], |id| crate::molecule_names::component(doc, *id));
    let ids: HashSet<_> = atoms.iter().copied().collect();
    if whole.is_empty() || whole.len() != atoms.len() || !whole.iter().all(|id| ids.contains(id)) {
        return Err("Select one whole molecule to number it".into());
    }
    place_whole(doc, whole, format, reference, None)
}

// The series matcher has already verified membership and measured each target.
fn place_whole(
    doc: &mut Document,
    whole: Vec<u64>,
    mut format: TextFormat,
    reference: Option<CompoundReference>,
    at: Option<Point>,
) -> Result<(), String> {
    let text = match &reference {
        Some(r) => r.checked_text()?,
        None => "1".into(),
    };
    let origin = at
        .or_else(|| anchor(doc, &whole))
        .map(|p| caption_origin(doc, p));
    if let Some(link) = doc.compound_numbers.iter_mut().find(|n| n.matches(&whole)) {
        if reference.is_some() {
            let caption = doc
                .annotations
                .iter_mut()
                .find(|a| a.id == link.annotation)
                .ok_or("Missing compound label.")?;
            link.replace_text(caption, text, origin);
            link.fixed = true;
            link.reference = reference;
        }
        return Ok(());
    }
    crate::graphics::table::require_same_cell(doc, &whole)?;
    let position = origin.ok_or("The molecule has no bounds")?;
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
        position,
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
        atoms: whole.clone(),
        text: caption.text.clone(),
        fixed: !sequential,
        reference,
    });
    doc.annotations.push(caption);
    if let Some(before) = before
        && let Err(error) =
            crate::graphics::table::inherit_attachment(&before, doc, &[annotation], &whole)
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
                        before: String::new(),
                        after: String::new(),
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
        link.replace_text(a, value.to_string(), None);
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
fn reading_order<'a>(
    doc: &Document,
    components: impl Iterator<Item = &'a [u64]>,
) -> Vec<(usize, Point)> {
    let tolerance = doc.drawing_style.bond_length_world * 0.25;
    let groups: Vec<_> = components.collect();
    let mut items: Vec<_> = placements(doc, groups.iter().copied())
        .into_iter()
        .zip(groups)
        .enumerate()
        .filter_map(|(i, (placement, atoms))| {
            let Placement { lo, hi, at } = placement?;
            Some((i, lo, hi, atoms.iter().copied().min().unwrap_or(0), at))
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
            row.into_iter().map(|item| (item.0, item.4))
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
    for (index, _) in reading_order(doc, components) {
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
    follow_captions(doc, before, false);
}

fn follow_captions(doc: &mut Document, before: &Document, edited: bool) {
    if before.compound_numbers.is_empty() || doc.compound_numbers.is_empty() {
        return;
    }
    let links: HashMap<_, _> = before
        .compound_numbers
        .iter()
        .map(|n| (n.annotation, n))
        .collect();
    let old: HashMap<_, _> = before.annotations.iter().map(|a| (a.id, a)).collect();
    let captions: HashMap<_, _> = doc
        .annotations
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id, i))
        .collect();
    let pairs: Vec<_> = doc
        .compound_numbers
        .iter()
        .filter_map(|link| {
            let id = link.annotation;
            let previous = links.get(&id)?;
            let first = old.get(&id)?;
            let &i = captions.get(&id)?;
            let now = doc.annotations.get(i)?;
            // Moving both the molecule and its annotation has already placed it.
            // Reflowing a managed number preserves its centre, not its top left.
            (first.position == now.position
                || edited
                    && (!link.fixed || link.reference.is_some())
                    && first.text != now.text
                    && first.centre().distance(now.centre()) < 0.001)
                .then_some((i, previous.atoms.as_slice(), link.atoms.as_slice()))
        })
        .collect();
    let from = placements(before, pairs.iter().map(|&(_, ids, _)| ids));
    let to = placements(doc, pairs.iter().map(|&(_, _, ids)| ids));
    let indicators: HashSet<_> = crate::atom_labels::indicator_atoms(doc).collect();
    let mut moved = false;
    for ((i, _, ids), (previous, current)) in pairs.into_iter().zip(from.into_iter().zip(to)) {
        // Indicator positions depend on preceding captions, even when the
        // underlying molecule itself hasn't moved.
        let at = if moved && ids.iter().any(|id| indicators.contains(id)) {
            anchor(doc, ids)
        } else {
            current.map(|p| p.at)
        };
        if let (Some(a), Some(b), Some(caption)) = (previous, at, doc.annotations.get_mut(i)) {
            moved |= b != a.at;
            caption.position = caption.position.offset(b.x - a.at.x, b.y - a.at.y);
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
    let pieces = crate::molecule_names::components(
        doc,
        links.iter().flat_map(|link| link.atoms.iter().copied()),
    );
    let mut owner = HashMap::new();
    for (i, piece) in pieces.iter().enumerate() {
        let preference = (
            std::cmp::Reverse(piece.len()),
            piece.iter().copied().min(),
            i,
        );
        owner.extend(piece.iter().map(|&id| (id, preference)));
    }
    let captions: HashSet<_> = doc.annotations.iter().map(|a| a.id).collect();
    let mut claimed = HashSet::new();
    let mut discarded = Vec::new();
    for mut link in links {
        if !captions.contains(&link.annotation) {
            continue;
        }
        let piece = link.atoms.iter().filter_map(|id| owner.get(id)).min();
        if let Some(&(_, _, index)) = piece
            && claimed.insert(index)
            && let Some(whole) = pieces.get(index)
        {
            link.atoms.clone_from(whole);
            doc.compound_numbers.push(link);
        } else {
            discarded.push(link.annotation);
        }
    }
    if !discarded.is_empty() {
        doc.delete(&discarded);
    }
    follow_captions(doc, before, true);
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
