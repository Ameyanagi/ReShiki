//! Undo and redo of drawing history.
use super::{App, chemistry_changed, pages};
use std::{borrow::Cow, collections::HashSet};

impl App {
    pub(super) fn history_command_name(&self, redo: bool) -> Cow<'static, str> {
        let action = if redo { "Redo" } else { "Undo" };
        if self.text_history_available(redo).is_some() {
            return action.into();
        }
        self.tab.history.operation(redo).map_or_else(
            || action.into(),
            |operation| format!("{action} {operation}").into(),
        )
    }

    pub(super) fn step_history(&mut self, redo: bool) {
        self.cancel_canvas_gesture();
        let before = self.tab.doc.clone();
        let operation = self.tab.history.operation(redo);
        let restored = self.tab.history.snapshot_id(redo);
        let selected_group = !before.outer_selected_groups(&self.tab.selected).is_empty();
        let changed = if !redo {
            self.tab.history.undo(&mut self.tab.doc)
        } else {
            self.tab.history.redo(&mut self.tab.doc)
        };
        if changed {
            self.xtb_mo_cancel_pending();
            if let Some((id, name)) = &mut self.tab.studio_placement_name
                && Some(*id) == restored
                && self.tab.path.is_none()
            {
                std::mem::swap(name, &mut self.tab.untitled_name);
                if let Some(inverse) = self.tab.history.snapshot_id(!redo) {
                    *id = inverse;
                }
            }
            // The canvas brightness is view state, which history leaves alone,
            // as is the calculation level.
            self.tab.doc.canvas_theme = before.canvas_theme;
            self.tab.doc.calc_level.clone_from(&before.calc_level);
            self.trim_histories(super::tabs::HISTORY_BYTES);
            self.tab
                .nmr
                .invalidate_if_changed(&self.tab.doc, self.tab.file_epoch);
            self.tab
                .keyboard_drawing
                .restore(redo, &self.tab.doc, self.tab.file_epoch);
            self.tab.recent_molecules.restore(redo, self.tab.file_epoch);
            let chemistry_changed = chemistry_changed(&before, &self.tab.doc);
            if chemistry_changed {
                self.reconcile_studio_sources(restored, !redo);
            }
            self.drawing_revised(chemistry_changed);
            if chemistry_changed {
                reshiki::atom_labels::clear_computed(&mut self.tab.doc);
            } else {
                // Derived labels may be reused without changing the geometry
                // recorded in this history snapshot.
                reshiki::atom_labels::copy_computed(&mut self.tab.doc, &before);
            }
            let ids: HashSet<_> = self.tab.doc.object_ids().collect();
            self.tab.selected.retain(|id| ids.contains(id));
            let previous_ids: HashSet<_> = before.object_ids().collect();
            let restored_group = self.tab.doc.groups.iter().any(|group| {
                group
                    .members
                    .iter()
                    .any(|id| self.tab.selected.contains(id))
                    && group
                        .members
                        .iter()
                        .all(|id| self.tab.selected.contains(id) || !previous_ids.contains(id))
            });
            if selected_group || restored_group {
                self.tab.selected = self.tab.doc.expand_groups(&self.tab.selected);
            }
            // A restored seat brings its assembly into the selection.
            self.tab.selected =
                reshiki::equipment::solve::closure(&self.tab.doc, &self.tab.selected);
            if self.tab.selected.is_empty()
                && let Some(id) = self.tab.caption_target.filter(|id| ids.contains(id))
            {
                self.tab.selected.push(id);
            }
            self.sync_typography();
            self.sync_graphics();
            self.sync_arrows();
            self.sync_bonds();
            if before.drawing_style != self.tab.doc.drawing_style {
                self.sync_drawing_defaults();
                self.tab.styles.editor = None;
            }
            if before.page_layout != self.tab.doc.page_layout {
                self.tab.pages.editor = self
                    .tab
                    .pages
                    .editor
                    .as_ref()
                    .map(|_| pages::Editor::new(&self.tab.doc, self.tab.file_epoch));
                if let Some(layout) = &self.tab.doc.page_layout {
                    self.tab.pages.active =
                        self.tab.pages.active.min(layout.count().saturating_sub(1));
                    self.fit_pages(Some(self.tab.pages.active));
                } else {
                    self.fit();
                }
            }
            self.status = operation
                .map(|operation| {
                    let action = if redo { "Redo" } else { "Undo" };
                    format!("{action} {operation}")
                })
                .or_else(|| self.xtb_history_status(before, redo))
                .unwrap_or_else(|| "History restored".into());
        }
    }
}

#[cfg(test)]
mod tests;
