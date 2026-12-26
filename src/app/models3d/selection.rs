//! A linked model frame can be selected independently of its source drawing.
use super::{App, Display, Edit, models3d};
use reshiki::editing::Transform;

impl App {
    pub(in crate::app) fn select_model_view(&mut self, atom: u64) -> bool {
        let Some(atoms) = self.model_view_atoms(atom) else {
            return false;
        };
        self.select_from_canvas(atoms, None);
        self.tab.selected_model_view = Some((atom, self.tab.file_epoch));
        self.sync_color_input();
        self.tab.keyboard_drawing.suspend();
        self.tab.hover = None;
        true
    }

    pub(in crate::app) fn model_view_atoms(&self, atom: u64) -> Option<Vec<u64>> {
        self.tab
            .doc
            .models
            .iter()
            .find(|model| model.display == Display::Both && model.contains(atom))
            .map(|model| model.linked_ids(&self.tab.doc))
            .filter(|atoms| atoms.contains(&atom))
    }

    /// File epochs prevent recycled atom IDs from reviving an old frame pick.
    /// Source IDs remain selected for the linked inspector and calculation UI.
    pub(in crate::app) fn selected_model_view(&self) -> Option<u64> {
        if let Some(view) = self.tab.view_selection.borrow().as_ref() {
            return *view
                .frame
                .get_or_init(|| self.resolve_selected_model_view());
        }
        self.resolve_selected_model_view()
    }

    fn resolve_selected_model_view(&self) -> Option<u64> {
        let (atom, epoch) = self.tab.selected_model_view?;
        if epoch != self.tab.file_epoch {
            return None;
        }
        let atoms = self.model_view_atoms(atom)?;
        // Frame selection setters keep drawing order, and ResizeModels keeps
        // the existing source selection when a separate frame is active.
        (atoms == self.tab.selected).then_some(atom)
    }

    /// Delete hides the separately selected frame, retaining its source,
    /// generated model and calculation data so it can be shown again.
    pub(in crate::app) fn delete_selected_model_view(&mut self) -> bool {
        let Some(atom) = self.selected_model_view() else {
            return false;
        };
        let Some(index) = self
            .tab
            .doc
            .models
            .iter()
            .position(|model| model.contains(atom))
        else {
            return false;
        };
        let before = self.tab.doc.clone();
        models3d::set_display(&mut self.tab.doc, index, Display::TwoD);
        self.set_selection(Vec::new());
        self.commit_model(before, false);
        if !self.error {
            self.status = "3D view hidden · 2D drawing and model retained".into();
        }
        true
    }

    pub(in crate::app) fn refuse_model_view_geometry(&mut self) -> bool {
        if self.selected_model_view().is_none() {
            return false;
        }
        self.status = "Select the 2D drawing to use this command".into();
        self.error = false;
        true
    }

    /// Turn the frame's model while the linked 2D geometry stays in place.
    /// Reflections have no view equivalent: they would change stereochemistry.
    pub(in crate::app) fn transform_model_view(&mut self, transform: Transform) -> bool {
        let Some(atom) = self.selected_model_view() else {
            return false;
        };
        let Some(model) = self
            .tab
            .doc
            .models
            .iter()
            .find(|model| model.contains(atom))
        else {
            return false;
        };
        let rotation = match transform {
            Transform::Rotate(degrees) if degrees.is_finite() => models3d::turn(
                model.rotation,
                (degrees % 360.).to_radians() * 100.,
                0.,
                true,
            ),
            Transform::TiltX(degrees) if degrees.is_finite() => models3d::turn(
                model.rotation,
                0.,
                -(degrees % 360.).to_radians() * 100.,
                false,
            ),
            Transform::TiltY(degrees) if degrees.is_finite() => models3d::turn(
                model.rotation,
                (degrees % 360.).to_radians() * 100.,
                0.,
                false,
            ),
            _ => return self.refuse_model_view_geometry(),
        };
        self.model_edit(Edit::ModelView {
            atoms: vec![atom],
            rotation,
        });
        true
    }
}

#[cfg(test)]
mod tests;
