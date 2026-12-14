//! "Align to key object": the transient designation of the object Align and
//! Distribute reference. A plain click on one piece of a 2+ selection makes it
//! the key. The designation is never saved to a file and is never its own undo
//! step; only the align or distribute result is undoable.
use super::{App, key_object};

/// The designated key object; its ids are the clicked object's ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyObject {
    pub ids: Vec<u64>,
}

/// The per-tab key-object state; the default has no key.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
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
}

impl App {
    /// A plain click inside a 2+ selection made the clicked piece the key:
    /// Align and Distribute reference it. The selection itself stays exactly
    /// as it was; designation changes no geometry and pushes no undo step.
    pub(super) fn designate_key_object(&mut self, ids: Vec<u64>) {
        debug_assert!(
            !ids.is_empty()
                && self.tab.selected.len() >= 2
                && ids.iter().all(|id| self.tab.selected.contains(id))
        );
        self.tab.key_object.key = Some(key_object::KeyObject { ids });
        self.status = "Key object set · Align and Distribute use it".into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Message;
    use crate::canvas::Edit;
    use reshiki::document::{Document, Point};
    use reshiki::editing::Arrange;

    fn doc_with_atoms(count: usize) -> Document {
        let mut doc = Document::default();
        for _ in 0..count {
            doc.add_atom("C", Point::new(0.0, 0.0));
        }
        doc
    }

    fn state_with_key(id: u64) -> State {
        State {
            key: Some(KeyObject { ids: vec![id] }),
        }
    }

    #[test]
    fn default_state_has_no_key() {
        let state = State::default();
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

    /// Three separate carbon atoms far apart: (0, 0), (300, -80) and (-150, 120).
    fn app_with_atoms() -> (App, Vec<u64>) {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = Document::default();
        let ids: Vec<u64> = [
            Point::new(0., 0.),
            Point::new(300., -80.),
            Point::new(-150., 120.),
        ]
        .into_iter()
        .map(|p| app.tab.doc.add_atom("C", p))
        .collect();
        (app, ids)
    }

    #[test]
    fn end_to_end_clicked_selection_and_arrangement_relative_to_the_key() {
        let (mut app, ids) = app_with_atoms();
        let (left, key_id, above) = (ids[0], ids[1], ids[2]);
        app.set_selection(vec![left, key_id, above]);

        // A plain click on one piece of the 2+ selection designates it as
        // the key object; designation pushes no undo step of its own.
        let before = app.tab.doc.clone();
        let revision = app.tab.revision;
        let _ = app.update(Message::Canvas(Edit::DesignateKeyObject(vec![key_id])));
        assert!(!app.error, "{}", app.status);
        assert_eq!(
            app.tab.key_object.key,
            Some(KeyObject { ids: vec![key_id] })
        );
        assert_eq!(app.tab.doc, before, "designation changes no geometry");
        assert_eq!(app.tab.revision, revision, "no undo step was pushed");
        assert_eq!(app.tab.selected, vec![left, key_id, above]);

        // Align relative to the key: the other atoms move onto the key's edge,
        // then onto its centre line; the key atom itself never moves.
        let _ = app.update(Message::Arrange(Arrange::AlignLeft));
        let at = |app: &App, id: u64| app.tab.doc.atom(id).unwrap().position;
        assert_eq!(at(&app, key_id), Point::new(300., -80.));
        assert!((at(&app, left).x - 300.).abs() < 1e-3);
        assert!((at(&app, above).x - 300.).abs() < 1e-3);
        assert!(at(&app, left).y.abs() < 1e-3);
        assert!((at(&app, above).y - 120.).abs() < 1e-3);

        let _ = app.update(Message::Arrange(Arrange::AlignVertical));
        assert_eq!(at(&app, key_id), Point::new(300., -80.));
        for id in [left, above] {
            let position = at(&app, id);
            assert!((position.x - 300.).abs() < 1e-3);
            assert!((position.y - (-80.)).abs() < 1e-3);
        }

        // A selection that leaves the key clears it silently.
        let _ = app.update(Message::Canvas(Edit::Select(vec![left, above])));
        assert_eq!(app.tab.key_object.key, None);
    }

    #[test]
    fn clicking_a_different_selected_piece_moves_the_key() {
        let (mut app, ids) = app_with_atoms();
        app.set_selection(ids.clone());
        let _ = app.update(Message::Canvas(Edit::DesignateKeyObject(vec![ids[0]])));
        assert_eq!(
            app.tab.key_object.key,
            Some(KeyObject { ids: vec![ids[0]] })
        );
        let _ = app.update(Message::Canvas(Edit::DesignateKeyObject(vec![ids[1]])));
        assert_eq!(
            app.tab.key_object.key,
            Some(KeyObject { ids: vec![ids[1]] })
        );
        assert_eq!(app.tab.selected, ids);
    }

    #[test]
    fn selecting_an_unselected_object_replaces_the_selection_without_a_key() {
        let (mut app, ids) = app_with_atoms();
        app.set_selection(ids[..2].to_vec());
        // The ordinary select path never designates a key.
        let _ = app.update(Message::Canvas(Edit::Select(vec![ids[2]])));
        assert_eq!(app.tab.selected, vec![ids[2]]);
        assert_eq!(app.tab.key_object, State::default());
    }
}
