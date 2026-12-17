//! Shared compound labels for one explicit numbering operation. The caller
//! chooses the source and document order. No file-local IDs cross documents.
use super::identity::Matcher;
use super::{
    CompoundNumber, CompoundReference, Document, TextFormat, family, identity, label, pin_edits,
    place_whole, reading_order,
};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, Default)]
pub enum SeriesScope<'a> {
    /// Batch default. Do not add any captions.
    #[default]
    Existing,
    All,
    /// Atom IDs seed whole connected components. Other labels are reserved.
    Selected(&'a [u64]),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SeriesChanges {
    pub added: usize,
    pub updated: usize,
}

impl SeriesChanges {
    pub fn changed(self) -> usize {
        self.added + self.updated
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompoundSeries {
    next: Option<u64>,
    by_identity: HashMap<String, String>,
    label_owners: HashMap<String, Option<String>>,
    families: HashSet<u64>,
}

impl CompoundSeries {
    pub fn new(start: u64) -> Result<Self, String> {
        if start == 0 {
            return Err("Start compound numbering at 1 or higher.".into());
        }
        Ok(Self::empty(Some(start)))
    }

    fn empty(next: Option<u64>) -> Self {
        Self {
            next,
            by_identity: HashMap::new(),
            label_owners: HashMap::new(),
            families: HashSet::new(),
        }
    }

    fn pending(&mut self) -> Pending<'_> {
        Pending {
            added: Self::empty(self.next),
            base: self,
        }
    }

    /// All linked labels in the chosen source are authoritative, even
    /// sequential numbers. Unlabeled molecules carry no assignment.
    pub fn from_source(source: &Document, start: u64) -> Result<Self, String> {
        let mut series = Self::new(start)?;
        let mut pending = series.pending();
        pending.read_labels(source, &mut Matcher::new(source), |_, _| true)?;
        pending.commit();
        if series.is_empty() {
            return Err("The source drawing has no shared compound labels.".into());
        }
        Ok(series)
    }

    pub fn len(&self) -> usize {
        self.by_identity.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_identity.is_empty()
    }

    /// Call for every target before assigning the first document in a batch.
    pub fn reserve_manual(&mut self, doc: &Document) -> Result<(), String> {
        if doc.compound_numbers.is_empty() {
            return Ok(());
        }
        let mut pending = self.pending();
        pending.read_labels(doc, &mut Matcher::new(doc), |_, automatic| !automatic)?;
        pending.commit();
        Ok(())
    }
}

// Assignments only accumulate. Keep one drawing's additions separate until
// all checks succeed, without copying earlier files' labels into every edit.
struct Pending<'a> {
    base: &'a mut CompoundSeries,
    added: CompoundSeries,
}

impl Pending<'_> {
    fn commit(self) {
        self.base.next = self.added.next;
        self.base.by_identity.extend(self.added.by_identity);
        self.base.label_owners.extend(self.added.label_owners);
        self.base.families.extend(self.added.families);
    }

    fn assigned(&self, key: &str) -> Option<&String> {
        self.added
            .by_identity
            .get(key)
            .or_else(|| self.base.by_identity.get(key))
    }

    fn read_labels(
        &mut self,
        doc: &Document,
        matches: &mut Matcher<'_>,
        include: impl Fn(&CompoundNumber, bool) -> bool,
    ) -> Result<(), String> {
        let captions: HashMap<_, _> = doc.annotations.iter().map(|a| (a.id, a)).collect();
        for link in &doc.compound_numbers {
            if identity::illustration(doc, &link.atoms) {
                continue;
            }
            let caption = captions
                .get(&link.annotation)
                .ok_or("A compound label has lost its annotation.")?;
            // An inline edit may still be pending pin_edits.
            let edited = caption.text != link.text;
            if include(link, !edited && link.is_automatic()) {
                let reservation = link.reservation(&caption.text)?;
                let text = reservation.as_ref();
                if link.reference.as_ref().is_some_and(|r| r.local) {
                    // Honor the number without exporting this exception as
                    // a rule for every visually identical structure.
                    self.reserve_label(text, matches.key(&link.atoms).ok().as_deref())?;
                    continue;
                }
                let key = matches
                    .key(&link.atoms)
                    .map_err(|e| format!("Cannot match compound “{text}”. {e}"))?;
                self.bind(&key, text)?;
            }
        }
        Ok(())
    }

    fn bind(&mut self, key: &str, text: &str) -> Result<(), String> {
        if text.trim().is_empty() || text.chars().any(char::is_control) {
            return Err("Use a nonempty compound label on one line.".into());
        }
        let text = text.trim();
        if let Some(other) = self.assigned(key) {
            if text != other {
                return Err(format!(
                    "The same compound has two labels, “{other}” and “{text}”."
                ));
            }
            return Ok(());
        }
        self.reserve_label(text, Some(key))?;
        self.added.by_identity.insert(key.into(), text.into());
        Ok(())
    }

    // An occurrence-only caption can reserve “3a” without assigning it
    // to any other molecule, including another copy of its own structure.
    fn reserve_label(&mut self, text: &str, owner: Option<&str>) -> Result<(), String> {
        let text = text.trim();
        if let Some(previous) = self
            .added
            .label_owners
            .get(text)
            .or_else(|| self.base.label_owners.get(text))
        {
            if previous.as_deref() != owner {
                return Err(format!("Two different compounds use label “{text}”."));
            }
        } else {
            self.added
                .label_owners
                .insert(text.into(), owner.map(str::to_owned));
            self.added.families.extend(family(text));
        }
        Ok(())
    }

    fn assignment(&mut self, key: &str) -> Result<String, String> {
        if let Some(text) = self.assigned(key) {
            return Ok(text.clone());
        }
        while let Some(n) = self.added.next {
            self.added.next = n.checked_add(1);
            if !self.added.families.contains(&n) && !self.base.families.contains(&n) {
                let text = n.to_string();
                self.bind(key, &text)?;
                return Ok(text);
            }
        }
        Err("No compound numbers remain. Choose a lower starting number.".into())
    }
}

impl CompoundSeries {
    /// Explicitly renumber automatic occurrences in reading order, including
    /// legacy sequential numbers. Keep all manual and out-of-scope labels.
    pub fn apply(
        &mut self,
        doc: &mut Document,
        scope: SeriesScope<'_>,
        format: TextFormat,
    ) -> Result<SeriesChanges, String> {
        if matches!(scope, SeriesScope::Existing) && doc.compound_numbers.is_empty() {
            return Ok(SeriesChanges::default());
        }
        self.assign(doc, scope, format, None)
    }

    /// Change one occurrence's local format and propagate just the label
    /// to its matches on this sheet. Automatic requests ignore reference.label.
    pub fn edit(
        &mut self,
        doc: &mut Document,
        atoms: &[u64],
        format: TextFormat,
        reference: CompoundReference,
    ) -> Result<SeriesChanges, String> {
        self.assign(doc, SeriesScope::All, format, Some((atoms, reference)))
    }

    fn assign(
        &mut self,
        doc: &mut Document,
        scope: SeriesScope<'_>,
        format: TextFormat,
        edit: Option<(&[u64], CompoundReference)>,
    ) -> Result<SeriesChanges, String> {
        let mut series = self.pending();
        let mut draft = doc.clone();
        pin_edits(&mut draft);
        let mut matches = Matcher::new(doc);
        let mut requested = match scope {
            SeriesScope::Existing => draft
                .compound_numbers
                .iter()
                .map(|n| n.atoms.clone())
                .collect(),
            SeriesScope::All => matches.components(draft.atoms.iter().map(|a| a.id)),
            SeriesScope::Selected(seeds) => matches.components(seeds.iter().copied()),
        };
        requested.retain(|atoms| !identity::illustration(&draft, atoms));
        if matches!(scope, SeriesScope::Selected(_)) && requested.is_empty() {
            return Err("Select at least one Chemistry or Reference molecule to number.".into());
        }
        let editing = edit
            .as_ref()
            .map(|(atoms, _)| matches.key(atoms))
            .transpose()?;
        // A user can rename the shared number from any of its copies. Only
        // explicitly changing an existing reference permits rewriting its
        // original assignment. Batch numbering still respects fixed numbers.
        let rename = edit.as_ref().and_then(|(atoms, next)| {
            let old = label(&draft, atoms)?.reference.as_ref()?;
            (!old.local && !next.local && !next.automatic && old.label != next.label)
                .then_some((&old.label, &next.label))
        });
        let mut writable = HashSet::new();
        let mut targets = Vec::new();
        for atoms in requested {
            let old = label(&draft, &atoms);
            let local = edit
                .as_ref()
                .filter(|(chosen, _)| chosen.first().is_some_and(|id| atoms.contains(id)));
            let mut reference = local
                .map(|(_, r)| r.clone())
                .or_else(|| old.and_then(|link| link.reference.clone()));
            if local.is_none() && old.is_some_and(|link| !link.is_automatic()) {
                let Some((from, to)) = rename else { continue };
                let Some(peer) = reference.as_mut().filter(|r| !r.local && r.label == *from) else {
                    continue;
                };
                peer.label.clone_from(to);
            }
            let key = match matches.key(&atoms) {
                Ok(key) => key,
                // An unrelated, unlabeled query must not block editing an
                // ordinary molecule. A whole-sheet request still reports it.
                Err(_) if editing.is_some() && local.is_none() && old.is_none() => continue,
                Err(e) => {
                    let id = atoms.first().copied().unwrap_or_default();
                    return Err(format!(
                        "Cannot match the molecule containing atom {id}. {e}"
                    ));
                }
            };
            if editing.as_ref().is_some_and(|selected| selected != &key) {
                continue;
            }
            if let Some(link) = old {
                writable.insert(link.annotation);
            }
            let reference = reference.unwrap_or_else(|| CompoundReference {
                label: String::new(),
                before: String::new(),
                after: String::new(),
                automatic: true,
                local: false,
            });
            if !reference.automatic {
                series.bind(&key, &reference.label)?;
            }
            targets.push((atoms, key, reference));
        }
        // Everything we will leave on the page is a reservation, including
        // automatic numbers belonging to unrelated, unselected molecules.
        series.read_labels(&draft, &mut matches, |link, _| {
            !writable.contains(&link.annotation)
        })?;
        let order = reading_order(&draft, targets.iter().map(|(atoms, _, _)| atoms.as_slice()));
        if order.len() != targets.len() {
            return Err("Cannot place a label on a molecule without bounds.".into());
        }
        let indicators: HashSet<_> = crate::atom_labels::indicator_atoms(&draft).collect();
        let mut changes = SeriesChanges::default();
        for (index, at) in order {
            let (atoms, key, reference) =
                targets.get_mut(index).ok_or("Missing compound target.")?;
            reference.label = series.assignment(key)?;
            match label(&draft, atoms) {
                None => changes.added += 1,
                Some(old) if old.reference.as_ref() == Some(reference) => continue,
                Some(_) => changes.updated += 1,
            }
            // Earlier captions can move an automatic atom or stereo indicator.
            let remeasure = changes.changed() > 1 && atoms.iter().any(|id| indicators.contains(id));
            place_whole(
                &mut draft,
                std::mem::take(atoms),
                format.clone(),
                Some(reference.clone()),
                (!remeasure).then_some(at),
            )?;
        }
        if changes.changed() > 0 {
            if let Some((atoms, _)) = edit {
                super::fit_caption(&mut draft, atoms);
            }
            draft.validate()?;
            *doc = draft;
        }
        series.commit();
        Ok(changes)
    }
}

#[cfg(test)]
mod tests;
