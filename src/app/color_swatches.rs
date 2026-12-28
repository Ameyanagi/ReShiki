//! The drawing owns its paint references and recent colors. Named swatches
//! belong to the user, and changing one never rewrites a drawing.
use super::{App, settings_page::Section};
use crate::appearance::SavedColor;
use reshiki::color_contrast::Rgb;
use reshiki::palette::{self, Color as Paint};

#[cfg(test)]
mod tests;

impl App {
    /// Remove only this label's local paint, preserving its font, the colors
    /// of other atoms and any separately styled annotations.
    pub(super) fn restore_atom_color(&mut self, id: u64) {
        let before = self.tab.doc.clone();
        let Some(atom) = self.tab.doc.atom_mut(id) else {
            return;
        };
        let old = atom
            .text_style
            .as_ref()
            .map_or(Paint::Ink, |style| style.color);
        if let Some(style) = &mut atom.text_style {
            style.color = Paint::Ink;
        }
        atom.display.color_override = false;
        atom.display.hydrogen_color = None;
        for style in [
            &mut atom.display.stereo.style,
            &mut atom.display.stereo_group.style,
        ]
        .into_iter()
        .chain(atom.display.number.as_mut().map(|number| &mut number.style))
        {
            if style.color == old {
                style.color = Paint::Ink;
            }
        }
        self.changed(before);
        self.sync_typography();
    }

    /// Automatic ink and paper have their own controls. Replacing all implicit
    /// defaults would also change indicators that have never been drawn.
    pub(super) fn document_colors(&self) -> Vec<(Paint, usize)> {
        let mut uses = palette::color_uses(&self.tab.doc);
        uses.retain(|(paint, _)| !matches!(paint, Paint::Ink | Paint::Paper));
        uses
    }

    pub(super) fn replace_document_paint(&mut self, old: Paint, new: Paint) {
        if old == new || matches!(old, Paint::Ink | Paint::Paper) || !self.finish_inline(true) {
            return;
        }
        let before = self.tab.doc.clone();
        palette::for_each_color_mut(&mut self.tab.doc, |paint| {
            if *paint == old {
                *paint = new;
            }
        });
        self.remember_custom(Some(new), &before);
        self.changed(before);
        self.sync_typography();
        self.sync_graphics();
        self.sync_bonds();
        self.sync_arrows();
    }

    pub(super) fn saved_colors(&self) -> &[SavedColor] {
        &self.appearance.saved_colors
    }

    pub(super) fn save_color(&mut self, name: String, rgb: Rgb) {
        let saved = &mut self.appearance.saved_colors;
        if let Some(color) = saved.iter_mut().find(|color| color.rgb == rgb) {
            color.name = name;
        } else {
            saved.push(SavedColor { name, rgb });
        }
        self.save_preference(Section::Appearance, "saved colors");
    }

    pub(super) fn update_saved_color(&mut self, old: Rgb, rgb: Rgb) -> bool {
        if old == rgb {
            return true;
        }
        let saved = &mut self.appearance.saved_colors;
        if saved.iter().any(|color| color.rgb == rgb) {
            self.status = "That color is already saved".into();
            return false;
        }
        let Some(color) = saved.iter_mut().find(|color| color.rgb == old) else {
            return false;
        };
        if color.name == palette::hex(old) {
            color.name = palette::hex(rgb);
        }
        color.rgb = rgb;
        self.save_preference(Section::Appearance, "saved colors");
        true
    }

    pub(super) fn remove_saved_color(&mut self, rgb: Rgb) {
        self.appearance
            .saved_colors
            .retain(|color| color.rgb != rgb);
        self.save_preference(Section::Appearance, "saved colors");
    }
}
