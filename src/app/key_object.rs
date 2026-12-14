//! "Align to key object": the transient designation of the object Align and
//! Distribute reference. The designation is never saved to a file and is never
//! its own undo step; only the align or distribute result is undoable.
use super::{App, key_object};

/// What the align-to-key-object operation is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// No key-object operation.
    #[default]
    Idle,
    /// Waiting for the next canvas click to designate the key object.
    Picking,
}

/// The designated key object; its ids are the clicked object's ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyObject {
    pub ids: Vec<u64>,
}

/// The per-tab key-object state; the default is [`Mode::Idle`] with no key.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    pub mode: Mode,
    pub key: Option<KeyObject>,
}

impl State {
    /// The key's ids while a designated key is still fully inside `selected`
    /// and still drawn; `None` otherwise.
    pub fn active(&self, doc: &reshiki::document::Document, selected: &[u64]) -> Option<&[u64]> {
        let key = self.key.as_ref()?;
        if key.ids.is_empty() || !key.ids.iter().all(|id| selected.contains(id)) {
            return None;
        }
        let live: std::collections::HashSet<u64> = doc.object_ids().collect();
        key.ids
            .iter()
            .all(|id| live.contains(id))
            .then_some(key.ids.as_slice())
    }

    /// Silently clears the designation once the key leaves the selection or
    /// the drawing loses it, so the outline disappears on its own.
    pub fn refresh(&mut self, doc: &reshiki::document::Document, selected: &[u64]) {
        if self.key.is_some() && self.active(doc, selected).is_none() {
            *self = State::default();
        }
    }

    /// Leaves the mode without designating anything, clearing partial state.
    pub fn cancel(&mut self) {
        *self = State::default();
    }
}

impl App {
    /// Enters pick mode from the Align menu or context menu: the next canvas
    /// click designates the key object. Nothing else changes.
    pub(super) fn align_to_key_object(&mut self) {
        if self.tab.selected.is_empty() {
            return;
        }
        self.tab.key_object.mode = key_object::Mode::Picking;
        self.status = "Click the object to align to · Esc cancels".into();
    }

    /// The canvas click while picking: its object becomes the key and joins
    /// the selection, and the mode returns to [`Mode::Idle`]. An empty click
    /// cancels the mode. Designation changes no geometry and pushes no undo
    /// step.
    pub(super) fn designate_key_object(&mut self, ids: Vec<u64>) {
        debug_assert!(self.tab.key_object.mode == key_object::Mode::Picking);
        if ids.is_empty() {
            self.tab.key_object.cancel();
            return;
        }
        let mut selected = self.tab.selected.clone();
        let additions: Vec<u64> = ids
            .iter()
            .copied()
            .filter(|id| !selected.contains(id))
            .collect();
        selected.extend(additions);
        self.set_selection(selected);
        self.tab.key_object.key = Some(key_object::KeyObject { ids });
        self.tab.key_object.mode = key_object::Mode::Idle;
        self.status = "Key object set · Align and Distribute use it".into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki::document::{Document, Point};

    fn doc_with_atoms(count: usize) -> Document {
        let mut doc = Document::default();
        for _ in 0..count {
            doc.add_atom("C", Point::new(0.0, 0.0));
        }
        doc
    }

    fn state_with_key(id: u64) -> State {
        State {
            mode: Mode::Idle,
            key: Some(KeyObject { ids: vec![id] }),
        }
    }

    #[test]
    fn default_state_is_idle_without_a_key() {
        let state = State::default();
        assert_eq!(state.mode, Mode::Idle);
        assert_eq!(state.key, None);
    }

    #[test]
    fn active_needs_the_key_inside_the_selection_and_the_drawing() {
        let doc = doc_with_atoms(2);
        let ids: Vec<u64> = doc.atoms.iter().map(|a| a.id).collect();
        let state = state_with_key(ids[0]);
        assert_eq!(state.active(&doc, &ids), Some(&ids[..1]));
        assert_eq!(state.active(&doc, &[ids[1]]), None);
        let mut missing = doc.clone();
        missing.atoms.clear();
        assert_eq!(state.active(&missing, &ids), None);
    }

    #[test]
    fn refresh_clears_when_the_key_leaves_the_selection() {
        let doc = doc_with_atoms(2);
        let ids: Vec<u64> = doc.atoms.iter().map(|a| a.id).collect();
        let mut state = state_with_key(ids[0]);
        state.refresh(&doc, &ids);
        assert!(state.key.is_some());
        state.refresh(&doc, &[]);
        assert_eq!(state, State::default());
    }

    #[test]
    fn refresh_clears_when_the_drawing_loses_the_key() {
        let doc = doc_with_atoms(2);
        let ids: Vec<u64> = doc.atoms.iter().map(|a| a.id).collect();
        let mut state = state_with_key(ids[0]);
        state.refresh(&doc, &ids);
        assert!(state.key.is_some());
        let mut doc = doc;
        doc.atoms.clear();
        state.refresh(&doc, &ids);
        assert_eq!(state, State::default());
    }

    #[test]
    fn cancel_clears_partial_state() {
        let mut state = State {
            mode: Mode::Picking,
            key: None,
        };
        state.cancel();
        assert_eq!(state, State::default());
    }
}