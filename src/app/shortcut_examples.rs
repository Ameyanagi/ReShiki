//! Bundled drawings as editable, unbound copies in a document tab, including mapped scan examples.
use super::{App, InspectorTab, Message};
use iced::Task;
use reshiki::{
    document::{Document, Point},
    style::DEFAULT as STYLE,
};

const NAME: &str = "Shortcut examples";

/// A mapped reaction that opens at its review, one click from Orbitals along the path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScanExample {
    /// Two ethylenes to cyclobutane: thermally forbidden, allowed with light.
    Cycloaddition,
    /// Butadiene and ethylene to cyclohexene: thermally allowed.
    DielsAlder,
}

impl ScanExample {
    pub(crate) const ALL: [Self; 2] = [Self::Cycloaddition, Self::DielsAlder];

    fn drawing(self) -> &'static [u8] {
        match self {
            Self::Cycloaddition => include_bytes!("../../assets/examples/wh-ethylene-ethylene.rsk"),
            Self::DielsAlder => include_bytes!("../../assets/examples/wh-butadiene-ethylene.rsk"),
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Cycloaddition => "[2+2] ethylene dimerization",
            Self::DielsAlder => "[4+2] Diels–Alder",
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Cycloaddition => "help-example-cycloaddition",
            Self::DielsAlder => "help-example-diels-alder",
        }
    }

    /// The footer button's short label.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Cycloaddition => "[2+2] example",
            Self::DielsAlder => "[4+2] example",
        }
    }
}

impl App {
    pub(super) fn open_shortcut_examples(&mut self) -> Task<Message> {
        self.help_open = false;
        self.commands.open = false;
        if let Err(error) = self.load_shortcut_examples() {
            self.status = format!("Could not open shortcut examples: {error}");
            self.error = true;
        }
        Task::none()
    }

    /// Open the example at its reaction review. Fit shows the whole reaction.
    pub(super) fn open_scan_example(&mut self, example: ScanExample) -> Task<Message> {
        self.help_open = false;
        self.commands.open = false;
        if !super::xtb::available() {
            self.status = "These examples need the xTB build".into();
            self.error = false;
            return Task::none();
        }
        // The bundled maps are the lesson: open them as pinned, not as old numbers.
        let pin = |doc: &mut Document| {
            for atom in doc.atoms.iter_mut().filter(|a| a.map_num != 0) {
                atom.map_origin = reshiki::document::MapOrigin::User;
            }
        };
        if let Err(error) = self.load_bundled(example.drawing(), example.name(), pin) {
            self.status = format!("Could not open the example: {error}");
            self.error = true;
            return Task::none();
        }
        self.status = format!(
            "{} · Orbitals along the path is in the review",
            example.name()
        );
        let Some(arrow) = self.tab.doc.reactions.first().map(|r| r.arrow) else {
            return Task::none();
        };
        self.tab.selected = vec![arrow];
        let review = self.xtb_open_scan_review(arrow);
        Task::done(Message::Fit).chain(review)
    }

    pub(super) fn load_shortcut_examples(&mut self) -> Result<(), String> {
        #[cfg(feature = "desktop-lite")]
        let drawing = &miniz_oxide::inflate::decompress_to_vec(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/shortcut-examples.rsk.deflate"
        )))
        .map_err(|e| e.to_string())?;
        #[cfg(not(feature = "desktop-lite"))]
        let drawing = include_bytes!("../../assets/examples/shortcut-examples.rsk");
        if !self.load_bundled(drawing, NAME, |_| {})? {
            return Ok(());
        }
        self.inspector_open = false;
        self.inspector_tab = InspectorTab::Properties;
        // Start at the common groups at a readable scale on the ordinary canvas.
        self.tab.camera.center = Point::new(STYLE.world(270.), STYLE.world(210.));
        self.tab.camera.zoom = 0.5;
        self.tab.fit_to_view = false;
        self.status = "Shortcut examples · Double-click to select, then copy".into();
        self.error = false;
        Ok(())
    }

    /// Show an unedited open copy, or a new unsaved one. True when newly loaded.
    fn load_bundled(
        &mut self,
        drawing: &[u8],
        name: &str,
        prepare: impl FnOnce(&mut Document),
    ) -> Result<bool, String> {
        let existing = self.strip().position(|tab| {
            tab.untitled_name.as_deref() == Some(name) && tab.path.is_none() && !self.edited(tab)
        });
        if let Some(index) = existing {
            self.select_tab(index);
            self.error = false;
            return Ok(false);
        }
        // Share the native file reader's byte-slice deserializer. A separate
        // string reader duplicates the entire document parser in Wasm.
        let mut doc: Document = serde_json::from_slice(drawing).map_err(|e| e.to_string())?;
        doc.validate()?;
        reshiki::atom_labels::clear_computed(&mut doc);
        prepare(&mut doc);
        self.target_tab();
        self.reset_tab();
        self.tab.doc = doc;
        self.tab.mark_saved(self.tab.doc.clone());
        self.tab.untitled_name = Some(name.into());
        self.sync_drawing_defaults();
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
