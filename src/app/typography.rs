use super::workspace::{command, muted_text, section};
use super::*;
use iced::widget::{Row, column, row, text, text_editor};
use iced::{Alignment, Length};
use reshiki::abbreviations::LabelAlignment;
use reshiki::palette::{Color as Paint, Palette};
use reshiki::typography::{
    NameMarkup, NameRun, Script, StyleChange, TextAlign, TextFormat, TextStyle,
};
use std::ops::Range;

pub(super) mod background;
#[cfg(test)]
mod caption_controls_tests;
mod shape_colors;

/// Widget id of the Properties caption editor.
pub(super) const CAPTION_EDITOR: &str = "properties-caption-editor";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ColorScope {
    #[default]
    All,
    Text,
    Bonds,
    Stroke,
    Fill,
    Rings,
    Highlights,
}
impl ColorScope {
    pub const ALL: [Self; 7] = [
        Self::All,
        Self::Text,
        Self::Bonds,
        Self::Stroke,
        Self::Fill,
        Self::Rings,
        Self::Highlights,
    ];
}
impl std::fmt::Display for ColorScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::All => "All selected",
            Self::Text => "Text",
            Self::Bonds => "Bonds",
            Self::Stroke => "Shape strokes",
            Self::Fill => "Shape fills",
            Self::Rings => "Ring interiors",
            Self::Highlights => "Highlights",
        })
    }
}

impl App {
    /// The selected atom and group labels with their alignment, each group
    /// once by its anchor.
    pub(super) fn selected_labels(&self) -> impl Iterator<Item = (u64, LabelAlignment)> + '_ {
        let doc = &self.tab.doc;
        let selected: &[u64] = if self.tab.inline_text.is_some() {
            &[]
        } else {
            &self.tab.selected
        };
        let mut seen = std::collections::HashSet::new();
        selected.iter().copied().filter_map(move |id| {
            let id = doc.abbreviation_containing(id).map_or(id, |g| g.anchor);
            if !seen.insert(id) {
                return None;
            }
            reshiki::atom_labels::alignment(doc, id).map(|alignment| (id, alignment))
        })
    }

    /// Outer None: no atom or group labels. Inner None: mixed alignments.
    /// While a label is typed, the alignment it will take.
    pub(super) fn selected_label_alignment(&self) -> Option<Option<LabelAlignment>> {
        if let Some(alignment) = self.atom_text_alignment() {
            return Some(Some(alignment));
        }
        let mut labels = self.selected_labels();
        let (_, first) = labels.next()?;
        Some(
            labels
                .all(|(_, alignment)| alignment == first)
                .then_some(first),
        )
    }

    pub(super) fn toolbar_alignment(&self) -> Option<TextAlign> {
        if self.tab.inline_text.is_some() {
            return Some(self.tab.caption_format.alignment);
        }
        let mut values = self
            .selected_labels()
            .map(|(_, alignment)| text_align(alignment))
            .chain(
                self.tab
                    .doc
                    .annotations
                    .iter()
                    .filter(|a| self.tab.selected.contains(&a.id))
                    .map(|a| Some(a.format.alignment)),
            );
        let Some(first) = values.next() else {
            return Some(self.tab.caption_format.alignment);
        };
        first.filter(|_| values.all(|value| value == first))
    }

    pub(super) fn apply_label_alignment(&mut self, alignment: LabelAlignment) {
        let labels: Vec<_> = self.selected_labels().collect();
        if labels.is_empty() {
            return;
        }
        let before = self.tab.doc.clone();
        for (id, _) in labels {
            reshiki::atom_labels::set_alignment(&mut self.tab.doc, id, alignment);
        }
        self.changed(before);
    }

    pub(super) fn text_range(&self) -> Option<Range<usize>> {
        super::inline_text::editor_range(&self.tab.caption_editor, &self.tab.caption)
    }
    pub(super) fn caption_script_active(&self, script: Script) -> bool {
        if self.tab.caption.is_empty() {
            return self.tab.caption_format.style.script == script;
        }
        let range = self.text_range().unwrap_or(0..self.tab.caption.len());
        !range.is_empty()
            && self
                .tab
                .caption
                .char_indices()
                .filter(|(offset, _)| range.contains(offset))
                .all(|(offset, _)| self.tab.caption_format.at(offset).script == script)
    }

    pub(super) fn toggled_caption_script(&self, script: Script) -> Script {
        if script != Script::Normal && self.caption_script_active(script) {
            Script::Normal
        } else {
            script
        }
    }

    /// The script the Style bar shows as active. Selected text labels report
    /// a script that covers the whole label; element atoms take their scripts
    /// from the chemistry and do not count.
    pub(super) fn toolbar_script(&self) -> Script {
        if self.tab.inline_text.is_some() || self.tab.caption_target.is_some() {
            if self.caption_script_active(Script::Subscript) {
                return Script::Subscript;
            }
            if self.caption_script_active(Script::Superscript) {
                return Script::Superscript;
            }
            return Script::Normal;
        }
        let mut scripts = self
            .tab
            .doc
            .atoms
            .iter()
            .filter(|atom| {
                self.tab.selected.contains(&atom.id)
                    && self.tab.doc.atom_visible(atom.id)
                    && self.tab.doc.abbreviation(atom.id).is_none()
                    && text_label(&self.tab.doc.generic, atom)
            })
            .map(|atom| {
                let runs = reshiki::typography::effective_label_runs(&atom.display);
                match runs.first() {
                    Some((_, script)) if runs.iter().all(|(_, current)| current == script) => {
                        *script
                    }
                    _ => Script::Normal,
                }
            });
        let Some(first) = scripts.next() else {
            return self.current_text_style().script;
        };
        if scripts.all(|script| script == first) {
            first
        } else {
            Script::Normal
        }
    }

    pub(super) fn current_text_style(&self) -> &TextStyle {
        if let Some(range) = self.text_range() {
            self.tab.caption_format.at(range.start)
        } else if self.tab.inline_text.is_some() || self.tab.caption_target.is_some() {
            let cursor = self.tab.caption_editor.cursor().position;
            let offset = self
                .tab
                .caption
                .split_inclusive('\n')
                .take(cursor.line)
                .map(str::len)
                .sum::<usize>()
                + cursor.column;
            self.tab
                .caption_format
                .at(offset.min(self.tab.caption.len().saturating_sub(1)))
        } else {
            &self.tab.caption_format.style
        }
    }
    /// An atom's color as a swatch: its explicit color, or its automatic theme
    /// ink as Ink or an exact color.
    pub(super) fn atom_paint(&self, atom: &reshiki::document::Atom) -> Paint {
        let (explicit, overridden) = self.tab.doc.abbreviation(atom.id).map_or_else(
            || {
                (
                    atom.text_style.as_ref().map_or(Paint::Ink, |s| s.color),
                    atom.display.color_override,
                )
            },
            |group| {
                (
                    group.text_style(&self.tab.doc).color,
                    group.color_override(&self.tab.doc),
                )
            },
        );
        if overridden || explicit != Paint::Ink {
            return explicit;
        }
        let rgb = self
            .tab
            .doc
            .canvas_theme
            .color(reshiki::canvas_theme::atom_color(&self.tab.doc, atom));
        if rgb == self.tab.doc.canvas_theme.color([0; 3]) {
            Paint::Ink
        } else {
            Paint::Custom(rgb)
        }
    }
    /// The interior color of each selected ring; None where it has no fill.
    pub(super) fn selected_ring_fills(&self) -> Vec<Option<Paint>> {
        reshiki::ring_fills::selected_cycles(&self.tab.doc, &self.tab.selected)
            .iter()
            .map(|atoms| {
                self.tab
                    .doc
                    .ring_fills
                    .iter()
                    .find(|fill| {
                        fill.atoms.len() == atoms.len()
                            && fill.atoms.iter().all(|id| atoms.contains(id))
                    })
                    .map(|f| f.color)
            })
            .collect()
    }
    pub(super) fn current_selection_color(&self) -> Option<Paint> {
        if matches!(self.tab.color_scope, ColorScope::Stroke | ColorScope::Fill) {
            return self.selected_shape_color();
        }
        if self.tab.color_scope == ColorScope::Highlights {
            let colors: Vec<_> =
                reshiki::highlights::selected_colors(&self.tab.doc, &self.tab.selected)
                    .into_iter()
                    .collect::<Option<_>>()?;
            return colors
                .first()
                .copied()
                .filter(|first| colors.iter().all(|c| c == first));
        }
        if self.tab.color_scope == ColorScope::Rings {
            let colors: Vec<_> = self
                .selected_ring_fills()
                .into_iter()
                .collect::<Option<_>>()?;
            return colors
                .first()
                .copied()
                .filter(|first| colors.iter().all(|c| c == first));
        }
        if (self.tab.inline_text.is_some() && self.tab.color_scope != ColorScope::Bonds)
            || self.tab.selected.is_empty()
            || (self.text_range().is_some()
                && self.tab.selected.len() == 1
                && self.tab.color_scope != ColorScope::Bonds)
        {
            return Some(self.current_text_style().color);
        }
        if let Some(atom) = self.selected_model_view() {
            if self.tab.color_scope == ColorScope::Bonds {
                return None;
            }
            return self
                .tab
                .doc
                .models
                .iter()
                .find(|model| model.contains(atom) && model.has_panel_labels())
                .map(|model| model.panel_label_color);
        }
        let selected: std::collections::HashSet<_> = self.tab.selected.iter().copied().collect();
        let hidden_panel_model_atoms: std::collections::HashSet<_> = self
            .tab
            .doc
            .models
            .iter()
            .filter(|model| {
                model.display == reshiki::models3d::Display::ThreeD && model.has_panel_labels()
            })
            .flat_map(|model| model.linked_ids(&self.tab.doc))
            .collect();
        let mut colors = Vec::new();
        if self.tab.color_scope != ColorScope::Bonds {
            // Mixed captions already establish a mixed selection. Check them
            // before resolving automatic ink for every selected atom.
            let mut captions = self
                .tab
                .doc
                .annotations
                .iter()
                .filter(|a| selected.contains(&a.id))
                .flat_map(|a| {
                    a.text
                        .is_empty()
                        .then_some(a.format.style.color)
                        .into_iter()
                        .chain(a.text.char_indices().map(|(i, _)| a.format.at(i).color))
                });
            if let Some(first) = captions.next() {
                colors.push(first);
                for color in captions {
                    if color != first {
                        return None;
                    }
                    colors.push(color);
                }
            }
            colors.extend(
                self.tab
                    .doc
                    .atoms
                    .iter()
                    .filter(|a| {
                        selected.contains(&a.id)
                            && !hidden_panel_model_atoms.contains(&a.id)
                            && self.tab.doc.atom_visible(a.id)
                    })
                    .map(|a| self.atom_paint(a)),
            );
            colors.extend(
                self.tab
                    .doc
                    .models
                    .iter()
                    .filter(|model| {
                        model.display == reshiki::models3d::Display::ThreeD
                            && model.has_panel_labels()
                            && model
                                .linked_ids(&self.tab.doc)
                                .iter()
                                .any(|id| selected.contains(id))
                    })
                    .map(|model| model.panel_label_color),
            );
            if self.tab.color_scope == ColorScope::Text {
                for g in self
                    .tab
                    .doc
                    .graphics
                    .iter()
                    .filter(|g| selected.contains(&g.id))
                {
                    if let Some(mo) = g.mo.as_deref() {
                        colors.push(mo.label_color.unwrap_or(g.style.stroke));
                    } else if g.path_animation.is_some() {
                        colors.push(g.style.stroke);
                    }
                }
            }
        }
        if self.tab.color_scope != ColorScope::Text {
            colors.extend(
                self.tab
                    .doc
                    .bonds
                    .iter()
                    .filter(|b| {
                        selected.contains(&b.a)
                            && selected.contains(&b.b)
                            && !(hidden_panel_model_atoms.contains(&b.a)
                                && hidden_panel_model_atoms.contains(&b.b))
                            && self.tab.doc.bond_visible(b.a, b.b)
                    })
                    .map(|b| b.color),
            );
        }
        if self.tab.color_scope == ColorScope::All {
            colors.extend(
                self.tab
                    .doc
                    .arrows
                    .iter()
                    .filter(|a| self.tab.selected.contains(&a.id))
                    .map(|a| a.appearance().color),
            );
            for g in self
                .tab
                .doc
                .graphics
                .iter()
                .filter(|g| self.tab.selected.contains(&g.id) && g.picture.is_none())
            {
                colors.push(g.style.stroke);
                if let Some(mo) = g.mo.as_deref()
                    && let Some(label_color) = mo.label_color
                {
                    colors.push(label_color);
                }
                colors.extend(g.style.fill.filter(|_| !g.is_icon()));
            }
        }
        colors
            .first()
            .copied()
            .filter(|first| colors.iter().all(|c| c == first))
    }
    pub(super) fn sync_color_input(&mut self) {
        let palette = Palette::of(&self.tab.doc);
        self.tab.text_color_input = self
            .current_selection_color()
            .map(|color| reshiki::palette::hex(palette.rgb(color)))
            .unwrap_or_default();
        self.flag_color_input(false);
    }
    pub(super) fn sync_typography(&mut self) {
        self.sync_text_background();
        if self.tab.inline_text.is_some() {
            self.sync_style_inputs();
            return;
        }
        let mut selected_atoms = self
            .tab
            .doc
            .atoms
            .iter()
            .filter(|a| self.tab.selected.contains(&a.id) && self.tab.doc.atom_visible(a.id));
        self.tab.labels.number = selected_atoms
            .next()
            .and_then(|a| a.display.number.as_ref())
            .map(|n| n.text.clone())
            .unwrap_or_default();
        if selected_atoms.next().is_some() {
            self.tab.labels.number.clear();
        }

        if let Some(label) = self
            .tab
            .doc
            .annotations
            .iter()
            .find(|a| self.tab.selected.contains(&a.id))
        {
            self.tab.caption = label.text.clone();
            self.tab.caption_editor =
                iced::widget::text_editor::Content::with_text(&self.tab.caption);
            self.tab.caption_format = label.format.clone();
            self.tab.caption_target = Some(label.id);
            if !matches!(
                self.inspector_tab,
                InspectorTab::Templates
                    | InspectorTab::Reactions
                    | InspectorTab::Assistant
                    | InspectorTab::Pages
            ) {
                self.inspector_open = true;
                self.inspector_tab = InspectorTab::Properties;
            }
        } else {
            self.tab.caption_target = None;
            self.tab.caption_editor =
                iced::widget::text_editor::Content::with_text(&self.tab.caption);
            if let Some(atom) = self
                .tab
                .doc
                .atoms
                .iter()
                .find(|a| self.tab.selected.contains(&a.id) && self.tab.doc.atom_visible(a.id))
            {
                self.tab.caption_format = TextFormat {
                    style: self.tab.doc.abbreviation(atom.id).map_or_else(
                        || {
                            atom.text_style
                                .clone()
                                .unwrap_or_else(|| self.tab.doc.drawing_style.text_style())
                        },
                        |group| group.text_style(&self.tab.doc),
                    ),
                    ..Default::default()
                };
            }
        }
        self.sync_style_inputs();
    }
    pub(super) fn sync_style_inputs(&mut self) {
        self.sync_arrow_label_gap_input();
        let style = self.current_text_style();
        let size = style.size_pt.to_string();
        self.tab.font_size_input = size;
        self.sync_color_input();
        self.tab.text_width_input = self
            .tab
            .caption_format
            .width_pt
            .map(|w| w.to_string())
            .unwrap_or_default();
    }
    pub(super) fn caption_action(&mut self, action: iced::widget::text_editor::Action) {
        use iced::widget::text_editor::{Action, Cursor, Edit, Position};
        if matches!(action, Action::Edit(Edit::Backspace))
            && self.tab.caption_editor.selection().is_none()
        {
            let editor = &mut self.tab.caption_editor;
            let end = editor.cursor().position;
            let start = editor.line(end.line).and_then(|line| {
                unicode_segmentation::UnicodeSegmentation::grapheme_indices(
                    line.text.get(..end.column)?,
                    true,
                )
                .next_back()
                .filter(|(_, cluster)| cluster.chars().count() > 1)
                .map(|(start, _)| start)
            });
            if let Some(column) = start {
                // Select logical bytes, not a visual Left motion: text may be
                // right-to-left. One edit then deletes the whole grapheme and
                // records one Undo step with its exact formatting range.
                editor.move_to(Cursor {
                    position: Position { column, ..end },
                    selection: Some(end),
                });
            }
        }
        let typed = matches!(action, Action::Edit(Edit::Insert(_)));
        self.edit_caption(action);
        if !typed {
            return;
        }
        // A typed shortcut such as -> becomes its symbol; Undo brings it back.
        let editor = &mut self.tab.caption_editor;
        let end = editor.cursor().position;
        let Some((len, symbol)) = editor.line(end.line).and_then(|line| {
            line.text
                .get(..end.column)
                .and_then(reshiki::symbols::expand)
        }) else {
            return;
        };
        // Select the shortcut's own bytes: arrow-key motions follow the
        // visual order, which runs the other way in right-to-left text.
        editor.move_to(Cursor {
            position: Position {
                column: end.column - len,
                ..end
            },
            selection: Some(end),
        });
        self.edit_caption(Action::Edit(Edit::Paste(std::sync::Arc::new(
            symbol.into(),
        ))));
    }
    fn edit_caption(&mut self, action: iced::widget::text_editor::Action) {
        let changed = action.is_edit();
        if changed {
            self.inline_checkpoint();
        }
        if let Some((text, replaced)) = super::inline_text::perform_editor_action(
            &mut self.tab.caption_editor,
            &self.tab.caption,
            action,
        ) {
            let typed = self
                .tab
                .caption_format
                .edited(&self.tab.caption, &text, replaced);
            let legend = self.tab.caption_target.is_some_and(|id| {
                self.tab
                    .doc
                    .reactions
                    .iter()
                    .any(|r| r.colors.as_ref().and_then(|c| c.legend) == Some(id))
            });
            if legend {
                reshiki::reaction_colors::untint_typed(
                    &self.tab.caption,
                    &text,
                    &mut self.tab.caption_format,
                    typed,
                );
            }
            self.tab.caption = text;
            self.auto_format_caption();
            if self.tab.inline_text.is_some() {
                self.sync_style_inputs();
                return;
            }
            let before = self.tab.doc.clone();
            let stays_centred = before
                .compound_numbers
                .iter()
                .any(|n| Some(n.annotation) == self.tab.caption_target);
            let new_text = self.tab.caption.clone();
            let new_format = self.tab.caption_format.clone();
            if let Some(label) = self.tab.doc.annotations.iter_mut().find(|a| {
                Some(a.id) == self.tab.caption_target && self.tab.selected.contains(&a.id)
            }) {
                super::inline_text::set_label_text(label, new_text, new_format, stays_centred);
            }
            self.changed(before);
        }
        self.sync_style_inputs();
    }
    fn apply_group_text_style(&mut self, change: &StyleChange) -> std::collections::HashSet<u64> {
        let mut styles: std::collections::HashMap<_, _> = self
            .tab
            .doc
            .abbreviations
            .iter()
            .filter(|group| {
                group
                    .members
                    .iter()
                    .any(|id| self.tab.selected.contains(id))
            })
            .map(|group| {
                (
                    group.anchor,
                    (
                        group.text_style(&self.tab.doc),
                        group.color_override(&self.tab.doc),
                    ),
                )
            })
            .collect();
        let mut members = std::collections::HashSet::new();
        for group in &mut self.tab.doc.abbreviations {
            if let Some((mut style, overridden)) = styles.remove(&group.anchor) {
                change.apply(&mut style);
                style.script = Script::Normal;
                style.formula = false;
                group.label_style = Some(style);
                group.label_color_override = overridden || matches!(change, StyleChange::Color(_));
                members.extend(group.members.iter().copied());
            }
        }
        members
    }

    pub(super) fn selected_text_boxes(&self) -> bool {
        self.tab
            .doc
            .annotations
            .iter()
            .any(|label| self.tab.selected.contains(&label.id))
    }

    pub(super) fn format_chemical_name(&mut self) {
        let before = self.tab.doc.clone();
        for label in &mut self.tab.doc.annotations {
            if self.tab.selected.contains(&label.id) {
                let text = NameMarkup {
                    text: label.text.clone(),
                    runs: label
                        .format
                        .spans
                        .iter()
                        .filter(|span| span.style.script == Script::Superscript)
                        .map(|span| (span.start..span.end, NameRun::Superscript))
                        .collect(),
                }
                .unicode()
                .text;
                let markup = reshiki::typography::name_markup(&text);
                markup.apply_to(&mut label.format);
                for name in &mut self.tab.doc.molecule_names {
                    if name.annotation == label.id && name.text == label.text {
                        name.text = markup.text.clone();
                    }
                }
                label.text = markup.text;
            }
        }
        self.changed(before);
        self.sync_typography();
    }

    pub(super) fn apply_text_style(&mut self, change: StyleChange) {
        if let StyleChange::Color(color) = change {
            self.apply_selection_color(color);
            return;
        }
        let range = self.text_range();
        self.inline_checkpoint();
        if matches!(change, StyleChange::Formula(_) | StyleChange::Script(_)) {
            self.manual_caption_format();
        }
        let before = self.tab.doc.clone();
        self.tab
            .caption_format
            .apply(&self.tab.caption, range.clone(), &change);
        if self.tab.inline_text.is_some() {
            self.sync_style_inputs();
            return;
        }
        for label in &mut self.tab.doc.annotations {
            if self.tab.selected.contains(&label.id) {
                let target_range = if Some(label.id) == self.tab.caption_target {
                    range.clone()
                } else {
                    None
                };
                label.format.apply(&label.text, target_range, &change);
            }
        }
        let group_members = self.apply_group_text_style(&change);
        for atom in &mut self.tab.doc.atoms {
            if self.tab.selected.contains(&atom.id) && !group_members.contains(&atom.id) {
                // The Style bar sends the toggled script (see toolbar_script);
                // a text label stores it as one run over the whole label.
                if let StyleChange::Script(script) = change
                    && text_label(&self.tab.doc.generic, atom)
                {
                    atom.display.label_scripts = vec![reshiki::typography::ScriptRun {
                        start: 0,
                        end: atom.display.variable.as_ref().map_or(0, String::len),
                        script,
                    }];
                }
                let style = atom
                    .text_style
                    .get_or_insert_with(|| self.tab.doc.drawing_style.text_style());
                change.apply(style);
                // Chemical scripts are derived from charge/isotope/H count.
                style.script = Script::Normal;
                style.formula = false;
            }
        }
        self.changed(before);
        self.sync_style_inputs();
    }
    pub(super) fn apply_ring_color(&mut self, color: Option<Paint>) {
        let before = self.tab.doc.clone();
        let count = reshiki::ring_fills::apply(&mut self.tab.doc, &self.tab.selected, color);
        self.remember_custom(color, &before);
        self.changed(before);
        self.sync_color_input();
        self.status = if count == 0 {
            "Select every atom of a ring to change its interior color".into()
        } else {
            format!(
                "{} {count} ring {}",
                if color.is_some() {
                    "Colored"
                } else {
                    "Cleared"
                },
                if count == 1 { "interior" } else { "interiors" }
            )
        };
    }
    pub(super) fn apply_ring_effect(&mut self, effect: reshiki::ring_fills::RingEffect) {
        let before = self.tab.doc.clone();
        let count = reshiki::ring_fills::set_effect(&mut self.tab.doc, &self.tab.selected, effect);
        self.changed(before);
        self.status = match count {
            0 => "Select a filled ring to change its effect".into(),
            1 => format!("{effect} ring fill"),
            n => format!("{effect} fill on {n} rings"),
        };
    }
    pub(super) fn apply_highlight_style(&mut self, style: reshiki::highlights::HighlightStyle) {
        let before = self.tab.doc.clone();
        if !reshiki::highlights::set_style(&mut self.tab.doc, style) {
            return;
        }
        self.changed(before);
        self.status = format!("{style} highlights in this drawing");
    }
    /// The effect every selected ring fill shares, if they share one.
    pub(super) fn selected_ring_effect(&self) -> Option<reshiki::ring_fills::RingEffect> {
        let cycles = reshiki::ring_fills::selected_cycles(&self.tab.doc, &self.tab.selected);
        let mut effects = self.tab.doc.ring_fills.iter().filter_map(|fill| {
            cycles
                .iter()
                .any(|atoms| {
                    fill.atoms.len() == atoms.len()
                        && fill.atoms.iter().all(|id| atoms.contains(id))
                })
                .then_some(fill.effect)
        });
        let first = effects.next()?;
        effects.all(|e| e == first).then_some(first)
    }
    pub(super) fn apply_highlight_color(&mut self, color: Option<Paint>) {
        let before = self.tab.doc.clone();
        let count = reshiki::highlights::apply(&mut self.tab.doc, &self.tab.selected, color);
        self.remember_custom(color, &before);
        self.changed(before);
        self.sync_color_input();
        self.status = if count == 0 {
            "Select atoms or bonds to change their highlights".into()
        } else if color.is_some() {
            "Highlights applied".into()
        } else {
            "Highlights cleared".into()
        };
    }
    /// Keep a custom color that was just used in the drawing for the picker.
    pub(super) fn remember_custom(&mut self, color: Option<Paint>, before: &Document) {
        if let Some(Paint::Custom(rgb)) = color
            && self.tab.doc != *before
        {
            self.tab.doc.remember_color(rgb);
        }
    }
    pub(super) fn apply_selection_color(&mut self, color: Paint) {
        if matches!(self.tab.color_scope, ColorScope::Stroke | ColorScope::Fill) {
            self.apply_shape_color(color);
            return;
        }
        if self.tab.color_scope == ColorScope::Highlights {
            self.apply_highlight_color(Some(color));
            return;
        }
        if self.tab.color_scope == ColorScope::Rings {
            self.apply_ring_color(Some(color));
            return;
        }
        if self.tab.inline_text.is_some() {
            if self.tab.color_scope != ColorScope::Bonds {
                self.inline_checkpoint();
                self.tab.caption_format.apply(
                    &self.tab.caption,
                    self.text_range(),
                    &StyleChange::Color(color),
                );
                self.sync_style_inputs();
            }
            return;
        }
        if let Some(atom) = self.selected_model_view() {
            let before = self.tab.doc.clone();
            if self.tab.color_scope != ColorScope::Bonds
                && let Some(model) = self
                    .tab
                    .doc
                    .models
                    .iter_mut()
                    .find(|model| model.contains(atom) && model.has_panel_labels())
            {
                model.panel_label_color = color;
            }
            let changed = before != self.tab.doc;
            self.remember_custom(Some(color), &before);
            self.changed(before);
            self.sync_style_inputs();
            self.tab.text_color_input =
                reshiki::palette::hex(Palette::of(&self.tab.doc).rgb(color));
            self.status = if changed {
                "Orbital label color updated".into()
            } else {
                format!(
                    "No color change · Apply to {}",
                    self.tab.color_scope.to_string().to_lowercase()
                )
            };
            return;
        }
        let before = self.tab.doc.clone();
        let selected: std::collections::HashSet<_> = self.tab.selected.iter().copied().collect();
        let hidden_panel_model_atoms: std::collections::HashSet<_> = before
            .models
            .iter()
            .filter(|model| {
                model.display == reshiki::models3d::Display::ThreeD && model.has_panel_labels()
            })
            .flat_map(|model| model.linked_ids(&before))
            .collect();
        let range = self.text_range().filter(|_| {
            self.tab.selected.len() == 1
                && self
                    .tab
                    .caption_target
                    .is_some_and(|id| self.tab.selected.contains(&id))
        });
        let text_only = range.is_some() && self.tab.color_scope != ColorScope::Bonds;
        let text = self.tab.color_scope != ColorScope::Bonds;
        let bonds = self.tab.color_scope != ColorScope::Text && !text_only;
        let visible_bonds: std::collections::HashSet<_> = self
            .tab
            .doc
            .bonds
            .iter()
            .filter(|bond| self.tab.doc.bond_visible(bond.a, bond.b))
            .map(|bond| (bond.a, bond.b))
            .collect();
        if text {
            let change = StyleChange::Color(color);
            self.tab
                .caption_format
                .apply(&self.tab.caption, range.clone(), &change);
            for label in &mut self.tab.doc.annotations {
                if self.tab.selected.contains(&label.id) {
                    label.format.apply(&label.text, range.clone(), &change);
                }
            }
            let group_members = if text_only {
                std::collections::HashSet::new()
            } else {
                self.apply_group_text_style(&change)
            };
            for atom in &mut self.tab.doc.atoms {
                if self.tab.selected.contains(&atom.id)
                    && !text_only
                    && !hidden_panel_model_atoms.contains(&atom.id)
                    && !group_members.contains(&atom.id)
                {
                    atom.display.color_override = true;
                    atom.display.hydrogen_color = None;
                    atom.text_style
                        .get_or_insert_with(|| self.tab.doc.drawing_style.text_style())
                        .color = color;
                    atom.display.stereo.style.color = color;
                    atom.display.stereo_group.style.color = color;
                    if let Some(number) = &mut atom.display.number {
                        number.style.color = color;
                    }
                }
            }
            if !text_only {
                for bond in &mut self.tab.doc.bonds {
                    if self.tab.selected.contains(&bond.a)
                        && self.tab.selected.contains(&bond.b)
                        && !(hidden_panel_model_atoms.contains(&bond.a)
                            && hidden_panel_model_atoms.contains(&bond.b))
                        && visible_bonds.contains(&(bond.a, bond.b))
                    {
                        bond.indicator.style.color = color;
                    }
                }
                for model in &mut self.tab.doc.models {
                    if model.display == reshiki::models3d::Display::ThreeD
                        && model.has_panel_labels()
                        && model
                            .linked_ids(&before)
                            .iter()
                            .any(|id| selected.contains(id))
                    {
                        model.panel_label_color = color;
                    }
                }
                if self.tab.color_scope == ColorScope::Text {
                    for graphic in &mut self.tab.doc.graphics {
                        if selected.contains(&graphic.id) {
                            if let Some(mo) = graphic.mo.as_deref_mut() {
                                mo.label_color = (color != graphic.style.stroke).then_some(color);
                            } else if graphic.path_animation.is_some() {
                                graphic.style.stroke = color;
                            }
                        }
                    }
                }
            }
        }
        if bonds {
            let picked = self.selected_bonds();
            for (index, bond) in self.tab.doc.bonds.iter_mut().enumerate() {
                if picked.contains(&index)
                    && !(hidden_panel_model_atoms.contains(&bond.a)
                        && hidden_panel_model_atoms.contains(&bond.b))
                    && visible_bonds.contains(&(bond.a, bond.b))
                {
                    bond.color = color;
                }
            }
        }
        if self.tab.color_scope == ColorScope::All && !text_only {
            for arrow in &mut self.tab.doc.arrows {
                if self.tab.selected.contains(&arrow.id) {
                    let mut style = arrow.appearance();
                    style.color = color;
                    arrow.style = Some(style);
                }
            }
            for graphic in &mut self.tab.doc.graphics {
                if self.tab.selected.contains(&graphic.id) && graphic.picture.is_none() {
                    graphic.style.stroke = color;
                    if let Some(mo) = graphic.mo.as_deref_mut() {
                        mo.label_color = None;
                    }
                    if graphic.style.fill.is_some() && !graphic.is_icon() {
                        graphic.style.fill = Some(color);
                    }
                }
            }
        }
        let changed = before != self.tab.doc;
        self.remember_custom(Some(color), &before);
        self.changed(before);
        self.sync_style_inputs();
        self.sync_graphics();
        self.sync_arrows();
        self.sync_bonds();
        self.tab.text_color_input = reshiki::palette::hex(Palette::of(&self.tab.doc).rgb(color));
        self.status = if text_only {
            "Text range recolored".into()
        } else if changed {
            format!(
                "Color applied to {}",
                self.tab.color_scope.to_string().to_lowercase()
            )
        } else if self.tab.selected.is_empty() && text {
            "Text color set · Select drawing objects to recolor them".into()
        } else {
            format!(
                "No color change · Apply to {}",
                self.tab.color_scope.to_string().to_lowercase()
            )
        };
    }
    pub(super) fn text_panel(&self) -> Element<'_, Message> {
        if self.tab.inline_text.is_some() {
            return column![
                section("Editing on canvas"),
                text("Select text in the canvas editor, then use the Style toolbar to format it.")
                    .size(12)
                    .style(muted_text),
                row![
                    command(
                        "Cancel",
                        Message::InlineText(super::inline_text::Action::Finish(false))
                    ),
                    command(
                        "Done",
                        Message::InlineText(super::inline_text::Action::Finish(true))
                    )
                ]
                .spacing(8),
                self.caption_spacing_control(),
                self.caption_width_control()
            ]
            .spacing(10)
            .into();
        }
        let selected = self
            .tab
            .caption_target
            .is_some_and(|id| self.tab.selected.contains(&id));
        if self.tool == Tool::Text && !selected {
            let mut body = column![
                section("Text labels"),
                text(
                    "Click the canvas to type a new label, or click an existing label to edit it."
                )
                .size(12)
                .style(muted_text),
                text("Use the Style toolbar for fonts, colors and chemical formulas.")
                    .size(11)
                    .style(muted_text),
            ]
            .spacing(9);
            let modifier = if crate::platform::mac() {
                "Option"
            } else {
                "Alt"
            };
            if let Some(label) = &self.last_label {
                body = body
                    .push(text(format!("Repeat: {}", label.text)).size(12))
                    .push(
                        text(format!(
                            "Double-click or {modifier}-click another atom · Esc clears"
                        ))
                        .size(11)
                        .style(muted_text),
                    );
            } else {
                body = body.push(
                    text(format!("After naming an atom, double-click or {modifier}-click another atom to repeat its label."))
                        .size(11).style(muted_text),
                );
            }
            return body.into();
        }
        let instruction: Element<'_, Message> = if let Some(editor) = self
            .tab
            .caption_target
            .filter(|_| selected)
            .and_then(|id| self.compound_caption_editor(id))
        {
            super::workspace::accessible_command(
                "edit-compound-caption",
                "Edit compound caption",
                "Edit compound caption…",
            )
            .on_press_maybe((!self.tab.busy).then_some(Message::CompoundLabels(editor)))
            .into()
        } else {
            text(if selected {
                "Changes appear on the drawing as you type."
            } else {
                "Write a label, choose its style, then click to place."
            })
            .size(11)
            .style(muted_text)
            .into()
        };
        let mut body = column![
            section(if selected { "Edit text" } else { "New text" }),
            instruction,
            text_editor(&self.tab.caption_editor)
                .id(CAPTION_EDITOR)
                .on_action(Message::CaptionAction)
                .placeholder("Reaction conditions, labels, notes…")
                .height(116)
                .size(14)
                .padding(10)
                .key_binding(|key| self.panel_key_binding(key)),
            text("Select part of the text to format it with the Style toolbar.")
                .size(11)
                .style(muted_text),
            self.caption_spacing_control().align_y(Alignment::Center),
            self.caption_width_control().align_y(Alignment::Center),
        ]
        .spacing(9);
        // A background box belongs to selected captions; the new-text draft
        // and the labels the Style toolbar formats have none to set. The
        // padding sits right below the wrap width, ahead of the section.
        if self.selected_annotations().next().is_some() {
            body = body.push(self.text_background_padding_control());
            body = body.push(self.text_background_section());
        }
        body.into()
    }

    pub(super) fn panel_key_binding(
        &self,
        key: text_editor::KeyPress,
    ) -> Option<text_editor::Binding<Message>> {
        if !matches!(key.status, text_editor::Status::Focused { .. }) {
            return text_editor::Binding::from_key_press(key);
        }
        if key.key == iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape) {
            // A bare Unfocus deliberately bubbles in Iced. Consume this
            // field's Escape before drawing Escape clears the selected caption.
            return Some(text_editor::Binding::Sequence(vec![
                text_editor::Binding::Unfocus,
            ]));
        }
        let message = if let Some(script) = super::inline_text::script_key(&key) {
            Some(Message::TextStyle(StyleChange::Script(
                self.toggled_caption_script(script),
            )))
        } else if key.modifiers.command()
            && !key.modifiers.alt()
            && let iced::keyboard::Key::Character(c) = &key.key
        {
            let style = self.current_text_style();
            match c.to_ascii_lowercase().as_str() {
                "z" => Some(if key.modifiers.shift() {
                    Message::Redo
                } else {
                    Message::Undo
                }),
                "b" => Some(Message::TextStyle(StyleChange::Bold(!style.bold))),
                "i" => Some(Message::TextStyle(StyleChange::Italic(!style.italic))),
                "u" => Some(Message::TextStyle(StyleChange::Underline(!style.underline))),
                _ => None,
            }
        } else {
            None
        };
        message
            .map(text_editor::Binding::Custom)
            .or_else(|| text_editor::Binding::from_key_press(key))
    }

    fn caption_spacing_control(&self) -> Row<'_, Message> {
        row![
            text("Line spacing").size(11).width(Length::Fill),
            crate::appearance::pick_list(
                [1.0_f32, 1.2, 1.5, 2.0],
                Some(self.tab.caption_format.line_spacing),
                Message::TextSpacing
            )
            .text_size(12)
            .padding(5)
        ]
    }

    fn caption_width_control(&self) -> Row<'_, Message> {
        row![
            text("Wrap width (pt)").size(11).width(Length::Fill),
            crate::appearance::text_input("Auto", &self.tab.text_width_input)
                .on_input(Message::TextWidth)
                .on_submit(Message::ApplyTextWidth)
                .size(12)
                .width(72)
                .padding(6)
        ]
    }

    pub(super) fn apply_paragraph(
        &mut self,
        alignment: Option<TextAlign>,
        spacing: Option<f32>,
        width: Option<Option<f32>>,
    ) {
        self.inline_checkpoint();
        let update = |format: &mut TextFormat| {
            if let Some(value) = alignment {
                format.alignment = value;
            }
            if let Some(value) = spacing {
                format.line_spacing = value;
            }
            if let Some(value) = width {
                format.width_pt = value;
            }
        };
        if self.tab.inline_text.is_some()
            || self.selected_labels().next().is_none()
            || self
                .tab
                .doc
                .annotations
                .iter()
                .any(|a| self.tab.selected.contains(&a.id))
        {
            update(&mut self.tab.caption_format);
        }
        if self.tab.inline_text.is_some() {
            self.sync_style_inputs();
            return;
        }
        let before = self.tab.doc.clone();
        if let Some(label_alignment) = alignment.and_then(|value| match value {
            TextAlign::Left => Some(LabelAlignment::Left),
            TextAlign::Center => Some(LabelAlignment::Center),
            TextAlign::Right => Some(LabelAlignment::Right),
            TextAlign::Justified => None,
        }) {
            for (id, _) in self.selected_labels().collect::<Vec<_>>() {
                reshiki::atom_labels::set_alignment(&mut self.tab.doc, id, label_alignment);
            }
        }
        for label in &mut self.tab.doc.annotations {
            if self.tab.selected.contains(&label.id) {
                update(&mut label.format);
            }
        }
        self.changed(before);
        self.sync_style_inputs();
    }
    pub(super) fn apply_font_size_input(&mut self) {
        match self.tab.font_size_input.parse::<f32>() {
            Ok(size) if size.is_finite() && (4.0..=144.0).contains(&size) => {
                self.apply_text_style(reshiki::typography::StyleChange::Size(size))
            }
            _ => {
                self.error = true;
                self.status = "Enter a font size from 4 to 144 pt".into();
            }
        }
    }
    pub(super) fn set_color_scope(&mut self, scope: ColorScope) {
        self.tab.color_scope = scope;
        self.sync_color_input();
        if scope == typography::ColorScope::Rings {
            self.status = "Ring interiors · Select a ring, then choose a Tint color".into();
        } else if scope == typography::ColorScope::Highlights {
            self.status = "Highlights · Select atoms or bonds, then choose a Tint color".into();
        }
    }
    pub(super) fn set_text_color_input(&mut self, value: String) {
        self.tab.text_color_input = value;
        self.flag_color_input(false);
    }
    pub(super) fn apply_text_color_input(&mut self) {
        if let Some(rgb) = reshiki::palette::parse_color(&self.tab.text_color_input) {
            // Typed colors are exact on both canvases.
            let color = reshiki::palette::Color::Custom(rgb);
            if self.tab.color_scope == typography::ColorScope::Rings {
                self.apply_ring_color(Some(color));
            } else {
                self.apply_text_style(reshiki::typography::StyleChange::Color(color));
            }
        } else {
            self.flag_color_input(true);
        }
    }
    pub(super) fn apply_text_width_input(&mut self) {
        let width = self.tab.text_width_input.trim();
        if width.is_empty() {
            self.apply_paragraph(None, None, Some(None));
        } else if let Ok(width) = width.parse::<f32>()
            && width.is_finite()
            && (10.0..=2000.0).contains(&width)
        {
            self.apply_paragraph(None, None, Some(Some(width)));
        } else {
            self.error = true;
            self.status = "Text width must be 10–2000 pt, or blank for automatic width".into();
        }
    }
}

/// A free text label on a dummy atom, which can carry manual scripts.
/// The caption alignment a label alignment shares: Left, Center or Right.
pub(super) fn text_align(alignment: LabelAlignment) -> Option<TextAlign> {
    match alignment {
        LabelAlignment::Left => Some(TextAlign::Left),
        LabelAlignment::Center => Some(TextAlign::Center),
        LabelAlignment::Right => Some(TextAlign::Right),
        LabelAlignment::Auto | LabelAlignment::Above => None,
    }
}

fn text_label(generic: &reshiki::generic::Generic, atom: &reshiki::document::Atom) -> bool {
    atom.element == "*" && atom.display.variable.is_some() && !generic.owns_label(atom.id)
}

#[cfg(test)]
mod tests;
