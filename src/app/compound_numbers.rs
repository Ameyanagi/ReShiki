//! Compound numbering uses the normal caption transaction and text editor.
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::app) mod batch;
mod dialog;
#[cfg(not(target_arch = "wasm32"))]
mod files;
#[cfg(not(target_arch = "wasm32"))]
mod office_objects;
#[cfg(not(target_arch = "wasm32"))]
mod office_package;
#[cfg(not(target_arch = "wasm32"))]
mod office_picture;
#[cfg(not(target_arch = "wasm32"))]
mod office_record;
#[cfg(not(target_arch = "wasm32"))]
mod office_storage;
#[cfg(not(target_arch = "wasm32"))]
mod office_word;
pub use dialog::Action;
pub(super) use dialog::{State, modal_key};

use super::App;
use reshiki::compound_numbers;

impl App {
    // A structured caption has one live field. A sequential number or a
    // hand-written override still uses the ordinary text editor.
    pub(super) fn compound_caption_editor(&self, id: u64) -> Option<Action> {
        self.tab
            .doc
            .compound_numbers
            .iter()
            .find(|link| link.annotation == id && link.reference.is_some())
            .map(|_| Action::Open(vec![id]))
    }

    pub(super) fn number_compound(&mut self, atoms: &[u64]) {
        if self.edit_captions(|doc, format, _| compound_numbers::number(doc, atoms, format)) {
            self.status = "Compound numbered".into();
        }
    }

    pub(super) fn renumber_compounds(&mut self) {
        if self.edit_captions(|doc, _, _| {
            compound_numbers::renumber(doc);
            Ok(())
        }) {
            self.status = "Compounds renumbered · Edited labels kept".into();
        }
    }
}

#[cfg(test)]
mod tests;
