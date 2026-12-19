//! Insert a snapshot as ordinary drawing objects in one document edit.
use super::*;
use crate::app::{focus_drawing, selection_edits::figure_below};
use iced::widget::column;
use reshiki::document::Point;

impl App {
    pub(in crate::app::inspector) fn isotope_action(
        &mut self,
        action: IsotopeAction,
    ) -> Task<Message> {
        match action {
            IsotopeAction::Inspect(source) => {
                let Some(cut) = self.measurement() else {
                    return Task::none();
                };
                if let Source::Fragment(i) = source
                    && i >= cut.pieces.len()
                {
                    return Task::none();
                }
                let task = if !self.inspector_open
                    || self.inspector_tab != InspectorTab::IsotopeEnvelope
                {
                    self.show_inspector_tab(InspectorTab::IsotopeEnvelope)
                } else {
                    None
                };
                if let Some(cut) = &mut self.tab.inspector_ui.ms_measurement {
                    cut.shown = source;
                }
                return task.unwrap_or_else(focus_drawing);
            }
            IsotopeAction::ForgetCut => self.tab.inspector_ui.ms_measurement = None,
            IsotopeAction::Format(mode) => self.tab.inspector_ui.isotope_format = mode,
            IsotopeAction::Insert | IsotopeAction::InsertAll => {
                if self.tab.busy
                    || self.tab.drawing_edit_active()
                    || self.refuse_model_view_geometry()
                {
                    return Task::none();
                }
                if let Err(problem) =
                    self.place_isotopes(matches!(action, IsotopeAction::InsertAll))
                {
                    self.error = true;
                    self.status = problem;
                }
            }
        }
        focus_drawing()
    }

    pub(in crate::app::inspector) fn ms_fragment_controls(&self) -> Option<Element<'_, Message>> {
        let cut = self.measurement()?;
        let mut heading = row![section("Last cut")].align_y(Alignment::Center);
        if self.tool.selects() {
            heading = heading.push(Space::new().width(Length::Fill)).push(
                accessible_command(
                    "isotope-forget-cut",
                    "Dismiss the last cut results",
                    "Dismiss",
                )
                .on_press(IsotopeAction::ForgetCut.message()),
            );
        }
        let mut controls = column![heading, self.insert_controls(true)].spacing(7);
        for (i, piece) in cut.pieces.iter().enumerate() {
            let name = format!("{} · {}", i + 1, self.shown_formula(&piece.formula));
            controls = controls.push(
                reshiki::accessibility::button(
                    format!("isotope-view-fragment-{i}"),
                    format!("Inspect fragment {name} at {:.6} Da", piece.exact_mass),
                    row![
                        text(name).size(12),
                        Space::new().width(Length::Fill),
                        text(format!("{:.4}", piece.exact_mass))
                            .size(12)
                            .font(iced::Font::MONOSPACE)
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([6, 8])
                .width(Length::Fill)
                .style(crate::appearance::secondary)
                .on_press(IsotopeAction::Inspect(Source::Fragment(i)).message()),
            );
        }
        Some(controls.into())
    }

    pub(super) fn insert_controls(&self, all: bool) -> Element<'_, Message> {
        let mode = self.tab.inspector_ui.isotope_format;
        let choice = tool_choice(
            "isotope",
            "format",
            "Insert a peak table, a spectrum or both",
            vec![InsertKind::Table, InsertKind::Spectrum, InsertKind::Both],
            Some(mode),
            |mode| IsotopeAction::Format(mode).message(),
        );
        let (id, name, label, action) = if all {
            (
                "isotope-insert-all",
                "Insert all fragments below the molecule",
                "Insert all below",
                IsotopeAction::InsertAll,
            )
        } else {
            (
                "isotope-insert",
                "Insert the isotope result below the molecule",
                "Insert below",
                IsotopeAction::Insert,
            )
        };
        let enabled = !self.tab.busy
            && !self.tab.drawing_edit_active()
            && (!all
                || self
                    .measurement()
                    .is_some_and(|cut| cut.pieces.iter().all(|p| !p.peaks.is_empty())));
        row![
            choice,
            Space::new().width(Length::Fill),
            accessible_command(id, name, label)
                .style(crate::appearance::primary)
                .on_press_maybe(enabled.then_some(action.message()))
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .into()
    }

    pub(super) fn insert_all_button(&self) -> Option<Element<'_, Message>> {
        let pieces = &self.measurement()?.pieces;
        let label = match pieces.len() {
            1 => "Insert fragment below".to_owned(),
            2 => "Insert both fragments below".to_owned(),
            count => format!("Insert all {count} fragments below"),
        };
        let enabled = !self.tab.busy
            && !self.tab.drawing_edit_active()
            && pieces.iter().all(|p| !p.peaks.is_empty());
        Some(
            reshiki::accessibility::button(
                "isotope-insert-all",
                label.clone(),
                text(label).size(12).width(Length::Fill).center(),
            )
            .width(Length::Fill)
            .padding([6, 8])
            .style(crate::appearance::secondary)
            .on_press_maybe(enabled.then_some(IsotopeAction::InsertAll.message()))
            .into(),
        )
    }

    fn place_isotopes(&mut self, all: bool) -> Result<(), String> {
        let cut = self.measurement();
        let results: Vec<_> = if all {
            cut.ok_or("Make a cut with MS Scissors first.")?
                .pieces
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, p)| (Source::Fragment(i), p))
                .collect()
        } else {
            vec![(
                cut.map_or(Source::Intact, |m| m.shown),
                self.shown_spectrum()?,
            )]
        };
        let mode = self.tab.inspector_ui.isotope_format;
        let doc = &self.tab.doc;
        let atoms: Vec<_> = results
            .iter()
            .flat_map(|(_, s)| s.ids.iter().copied())
            .collect();
        let parent: Vec<_> = reshiki::reactions::molecules(doc, &atoms)
            .into_iter()
            .flatten()
            .collect();

        // Keep the same fragment numbering as the canvas. Each group is movable on its own.
        let entries: Vec<_> = results
            .iter()
            .map(|(source, spectrum)| {
                let formula = self.shown_formula(&spectrum.formula);
                let title = match source {
                    Source::Intact => formula,
                    Source::Fragment(i) => format!("{}  ·  {formula}  ·  {}", i + 1, spectrum.kind),
                };
                let (width, height) = figure::size(doc, &title, &spectrum.peaks, mode);
                (title, spectrum, width, height)
            })
            .collect();
        let columns = (entries.len() as f32).sqrt().ceil() as usize;
        let gap = doc.drawing_style.bond_length_world;
        let mut size = Point::default();
        let mut rows = Vec::new();
        for row in entries.chunks(columns) {
            let width = row.iter().map(|e| e.2).sum::<f32>() + gap * (row.len() - 1) as f32;
            let height = row.iter().map(|e| e.3).fold(0., f32::max);
            size.x = size.x.max(width);
            rows.push((row, width, size.y));
            size.y += height + gap;
        }
        size.y -= gap;
        let origin = figure_below(doc, &parent, size)
            .ok_or("Choose a molecule to insert the isotope result below.")?;
        let mut placed = doc.clone();
        let mut members = Vec::new();
        for (row, width, y) in rows {
            let mut x = (size.x - width) / 2.;
            for (title, spectrum, width, _) in row {
                members.extend(figure::insert(
                    &mut placed,
                    origin.offset(x, y),
                    title,
                    spectrum.exact_mass,
                    &spectrum.peaks,
                    self.toolbar.ms_label_threshold,
                    mode,
                )?);
                x += width + gap;
            }
        }
        let before = std::mem::replace(&mut self.tab.doc, placed);
        self.changed(before);
        if self.error {
            return Ok(());
        }
        self.select_tool(Tool::Select);
        self.select_placed_figure(members);
        let mut bounds = parent;
        bounds.extend(&self.tab.selected);
        if let Some((lo, hi)) = reshiki::scene::selection_bounds(&self.tab.doc, &bounds) {
            self.reveal_placed_figure(lo, hi);
        }
        self.status = "Inserted below the molecule. Drag to reposition.".into();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Edit;
    use reshiki::scene;

    fn molecule() -> (App, u64, u64) {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let c = app.tab.doc.add_atom("C", Point::new(50., 80.));
        let cl = app.tab.doc.add_atom("Cl", Point::new(92., 80.));
        app.tab.doc.add_bond(c, cl, 1, "plain");
        app.tab.saved = app.tab.doc.clone();
        (app, c, cl)
    }

    fn cut(app: &mut App, a: u64, b: u64) {
        let _ = app.update(Message::Tool(Tool::MsScissors));
        let fragments = reshiki_model::ms_scissors::prepare(&app.tab.doc, a)
            .unwrap()
            .fragments(&[(a, b)])
            .unwrap()
            .into_iter()
            .map(|p| Spectrum {
                ids: p.ids,
                formula: p.formula,
                kind: "Radical".into(),
                exact_mass: p.exact_mass,
                peaks: isotopes::envelope(&p.atoms).unwrap().into(),
            })
            .collect();
        let _ = app.update(Message::Canvas(Edit::MsFragments(fragments)));
        let _ = app.update(Message::Tool(Tool::Select));
        assert_eq!(app.tool, Tool::Select);
        assert!(!app.tab.history.can_undo());
    }

    #[test]
    fn independent_envelope_inserts_below_the_complete_parent_and_skips_existing_tables() {
        let (mut app, c, cl) = molecule();
        let original = app.tab.doc.clone();
        app.set_selection(vec![cl]);
        let _ = app.update(Message::Inspector(InspectorTab::IsotopeEnvelope));
        let _ = app.update(IsotopeAction::Insert.message());
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.tab.doc.groups.len(), 1);
        assert!(app.active_table_cell().is_none());
        assert!(app.tab.doc.graphics[0].table.is_some());
        assert!(app.tab.doc.annotations.iter().any(|a| a.text == "CH₃Cl"));
        let (lo, hi) = scene::selection_bounds(&app.tab.doc, &app.tab.selected).unwrap();
        let (left, right) = scene::selection_bounds(&original, &[c, cl]).unwrap();
        assert!(lo.y > right.y);
        assert!((lo.x + hi.x - left.x - right.x).abs() < 2.);
        let first = app.tab.doc.clone();
        let _ = app.update(IsotopeAction::Format(InsertKind::Spectrum).message());
        let _ = app.update(IsotopeAction::Insert.message());
        assert_eq!(app.tab.doc.groups.len(), 2, "{}", app.status);
        assert_eq!(
            app.tab
                .doc
                .graphics
                .iter()
                .filter(|g| g.table.is_some())
                .count(),
            1
        );
        assert!(
            scene::selection_bounds(&app.tab.doc, &app.tab.selected)
                .unwrap()
                .0
                .y
                > hi.y
        );
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, first);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, original);
    }

    #[test]
    fn last_cut_survives_done_and_table_edits_and_inserts_all_in_one_step() {
        let (mut app, c, cl) = molecule();
        let original = app.tab.doc.clone();
        cut(&mut app, c, cl);
        let _ = app.update(Message::Inspector(InspectorTab::IsotopeEnvelope));
        assert_eq!(app.shown_spectrum().unwrap().formula, "CH₃Cl");
        let _ = app.update(IsotopeAction::Inspect(Source::Fragment(0)).message());
        assert_eq!(app.shown_spectrum().unwrap().formula, "CH₃");
        assert!(app.isotope_peak_list().unwrap().contains("15.023475"));
        let _ = app.update(IsotopeAction::InsertAll.message());
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.tab.doc.atoms, original.atoms);
        assert_eq!(app.tab.doc.bonds, original.bonds);
        assert_eq!(app.tab.doc.groups.len(), 2);
        assert!(app.active_table_cell().is_none());
        assert_eq!(
            app.tab
                .doc
                .graphics
                .iter()
                .filter(|g| g.table.is_some())
                .count(),
            2
        );
        assert!(
            app.tab
                .doc
                .annotations
                .iter()
                .any(|a| a.text.contains("CH₃  ·  Radical"))
        );
        assert_eq!(app.measurement().unwrap().pieces.len(), 2);
        let placed = app.tab.doc.clone();
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, original);
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, placed);
        let _ = app.update(IsotopeAction::Insert.message());
        assert_eq!(app.tab.doc.groups.len(), 3);
        assert_eq!(
            app.tab
                .doc
                .annotations
                .iter()
                .filter(|a| a.text.contains("CH₃  ·  Radical"))
                .count(),
            2
        );
    }

    #[test]
    fn selecting_or_opening_a_different_molecule_returns_to_intact_and_keeps_the_cut() {
        let (mut app, c, cl) = molecule();
        let br = app.tab.doc.add_atom("Br", Point::new(500., 80.));
        app.tab.doc.atoms[2].charge = -1;
        app.set_selection(vec![c]);
        cut(&mut app, c, cl);
        let _ = app.update(IsotopeAction::Inspect(Source::Fragment(0)).message());
        assert_eq!(app.shown_spectrum().unwrap().formula, "CH₃");
        app.set_selection(vec![br]);
        assert_eq!(app.shown_spectrum().unwrap().ids, [br]);
        let _ = app.update(IsotopeAction::Inspect(Source::Fragment(1)).message());
        assert_eq!(app.shown_spectrum().unwrap().ids, [cl]);
        let _ = app.update(Message::Inspector(InspectorTab::Properties));
        let _ = app.update(Message::Inspector(InspectorTab::IsotopeEnvelope));
        assert_eq!(app.shown_spectrum().unwrap().ids, [br]);
        assert_eq!(app.measurement().unwrap().pieces.len(), 2);
    }

    #[test]
    fn clear_or_a_different_chemistry_or_file_forgets_last_cut_but_keeps_placed_snapshots() {
        let (mut app, c, cl) = molecule();
        cut(&mut app, c, cl);
        let _ = app.update(Message::Canvas(Edit::MsFragments(Vec::new())));
        assert!(app.measurement().is_none());
        cut(&mut app, c, cl);
        app.tab.file_epoch += 1;
        assert!(app.measurement().is_none());
        cut(&mut app, c, cl);
        let _ = app.update(IsotopeAction::InsertAll.message());
        let before = app.tab.doc.clone();
        app.tab.doc.atoms[1].element = "Br".into();
        app.changed(before.clone());
        assert!(app.measurement().is_none());
        assert_eq!(app.tab.doc.annotations, before.annotations);
        let before = app.tab.doc.clone();
        let _ = app.update(IsotopeAction::InsertAll.message());
        assert!(app.error);
        assert_eq!(app.tab.doc, before);
    }
}
